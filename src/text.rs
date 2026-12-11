//! Texts: the word scanner, the reading cache, the context walk and the thread pool. read and ipa in lib.rs come here.
//! scan finds the words, each distinct key is read once per cache, and Walk gives each word the reading it takes
//! before its next word.
//! - Word: a run of letters joined by inner apostrophes or hyphens (scan).
//! - Key: the string that is read and cached for a word (Token::key).
//! - Cache: key to packed reading and set bits (context.rs), and for read key to its readings with probabilities
//!   (dist.rs). Its locks are never held while words are read.
//! - Pool: the thread pool of the process that built it. A forked child builds its own. WebAssembly has none.

use crate::context::{Action, Context, Gap, Prev, Take};
use crate::dist::Dist;
use crate::features::Form;
use crate::word::{Language, lower_first};
#[cfg(not(target_family = "wasm"))]
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_script::UnicodeScript;

/// A call that finds more than CAP words in the cache empties it first.
const CAP: usize = 500_000;
/// The least number of new words that are read on the thread pool.
const PAR: usize = 64;
/// The longest word in characters. A longer run is not read.
pub(crate) const LONG: usize = 128;
/// The least text length in bytes that ipa cuts into pieces for the thread pool.
const BIG: usize = 1 << 20;
/// The first character of the cache key of a word in capitals on a line in capitals (Token::key).
pub(crate) const CAPS: char = '\u{1}';

#[cfg(not(target_family = "wasm"))]
type Pool = rayon::ThreadPool;

/// WebAssembly has no threads, so it has no pool: Pool has no value, and pool is always None.
#[cfg(target_family = "wasm")]
enum Pool {}

#[cfg(target_family = "wasm")]
impl Pool {
    fn current_num_threads(&self) -> usize {
        match *self {}
    }
}

#[cfg(target_family = "wasm")]
fn pool() -> Option<&'static Pool> {
    None
}

/// f of each item of xs, in order, on pool if given.
fn map<T: Sync, R: Send>(pool: Option<&Pool>, xs: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    match pool {
        #[cfg(not(target_family = "wasm"))]
        Some(pool) => pool.install(|| xs.par_iter().map(f).collect()),
        #[cfg(target_family = "wasm")]
        Some(pool) => match *pool {},
        None => xs.iter().map(f).collect(),
    }
}

/// The rayon pool of this process and the process id that built it. A pool is leaked, never freed, so a pointer
/// stays valid. No lock guards it, because a lock held by another thread at a fork would stay locked in the child.
#[cfg(not(target_family = "wasm"))]
static POOL: AtomicPtr<(u32, rayon::ThreadPool)> = AtomicPtr::new(std::ptr::null_mut());

/// The thread pool of this process, built on first use, or None if it cannot be built (words are then read
/// serially). A pool inherited through fork has no worker threads in the child, so the child builds its own.
#[cfg(not(target_family = "wasm"))]
fn pool() -> Option<&'static rayon::ThreadPool> {
    let pid = std::process::id();
    let old = POOL.load(Ordering::Acquire);
    if let Some((owner, x)) = unsafe { old.as_ref() }
        && *owner == pid
    {
        return Some(x);
    }
    // The inherited pool is replaced, not dropped: ThreadPool::drop locks each worker's sleep mutex (rayon-core
    // 1.13.0, Registry::terminate), and a mutex a worker held at the fork stays locked in the child.
    let new = Box::into_raw(Box::new((pid, rayon::ThreadPoolBuilder::new().build().ok()?)));
    match POOL.compare_exchange(old, new, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => unsafe { new.as_ref() }.map(|(_, x)| x),
        Err(won) => {
            drop(unsafe { Box::from_raw(new) });
            unsafe { won.as_ref() }.map(|(_, x)| x)
        }
    }
}

/// A character inside a word: alphanumeric, or a combining mark other than a variation selector.
pub(crate) fn is_letter(c: char) -> bool {
    c.is_alphanumeric() || !c.is_ascii() && is_combining_mark(c) && !matches!(c, '\u{fe00}'..='\u{fe0f}')
}

pub(crate) fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’' | '‘' | 'ʼ')
}

/// The apostrophes and the accents ´ and ` typed for one, which a key may keep at its edge (l´ before a word).
pub(crate) fn is_edge_apostrophe(c: char) -> bool {
    is_apostrophe(c) || matches!(c, '´' | '`')
}

/// The soft hyphen, the zero-width characters and the bidi format characters. They join the letters on both sides
/// into one word and are dropped from its key (word::straight).
pub(crate) fn joiner(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// The hyphens that split a word into parts: - and U+2010, U+2011.
pub(crate) fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

/// The start of the key of a word that starts at byte start of s: with the dot before it after a letter and a dot
/// (a chain like z.B.), else with an apostrophe right before it. A capitalised word glued on after a dot and a word of
/// two or more letters (va.Il, St.Gallen) is no chain piece, unless a dot follows it and it has at most four letters
/// (M.Sc., Co.Ltd.). An apostrophe counts only where the language writes them (apostrophe).
fn key_start(s: &str, start: usize, apostrophe: bool) -> usize {
    let piece = |c: char| c.is_alphabetic() || is_letter(c) && !c.is_numeric();
    let mut before = s[..start].chars().rev();
    match before.next() {
        Some('.') if before.next().is_some_and(piece) && !(before.next().is_some_and(piece) && glued(&s[start..])) => {
            start - 1
        }
        Some(c) if apostrophe && is_edge_apostrophe(c) => start - c.len_utf8(),
        _ => start,
    }
}

/// Whether x starts with a capitalised word of two or more letters that no dot follows (Il, Müller, Then), or of more
/// than four letters, too long for a chain piece (Gallen.).
fn glued(x: &str) -> bool {
    let word = x.trim_start_matches(|c: char| c.is_alphabetic() || is_combining_mark(c));
    let mut letters = x[..x.len() - word.len()].chars().filter(|&c| c.is_alphabetic());
    x.starts_with(char::is_uppercase)
        && letters.nth(1).is_some()
        && (!word.starts_with('.') || letters.nth(2).is_some())
}

/// The start of the key of a unit symbol (see scan) at byte start of s: with the mark right before it, else start.
fn unit_start(s: &str, start: usize) -> usize {
    let before = &s[..start];
    let lower = s[start..].chars().next().is_some_and(char::is_lowercase);
    match before.chars().next_back() {
        // °C
        Some(c @ '°') => start - c.len_utf8(),
        // An ordinal indicator after a number: 1.º, 2.ª
        Some('.')
            if before[..start - 1].chars().next_back().is_some_and(char::is_numeric)
                && matches!(s[start..].chars().next(), Some('ª' | 'º')) =>
        {
            start - 1
        }
        // km/h, kW·h, but I/O
        Some(c @ ('/' | '·')) if lower && !slashes(s, start) => start - c.len_utf8(),
        // 12 m, 250 ml, 4x100 m, also after a thin or narrow space, but not after a model or user name (CD4 T, A400 M)
        Some(c) if c.is_whitespace() && number(s, start) => start - c.len_utf8(),
        _ => start,
    }
}

/// Whether the letter at byte start of s is one of three or more single letters joined by / (m/w/d), so no unit
/// symbol. Only two parts on each side are looked at, so the answer is the same along a run of any length.
fn slashes(s: &str, start: usize) -> bool {
    let mut after = s[start..].chars();
    after.next().is_some_and(char::is_alphabetic)
        && !after.clone().next().is_some_and(char::is_alphanumeric)
        && singles(s[..start].chars().rev()) + singles(after) >= 2
}

/// How many single letters, at most two, follow in c, each after a /.
fn singles(c: impl Iterator<Item = char>) -> usize {
    let (mut c, mut n) = (c.peekable(), 0);
    while n < 2
        && c.next() == Some('/')
        && c.next().is_some_and(char::is_alphabetic)
        && !c.peek().is_some_and(|x| x.is_alphanumeric())
    {
        n += 1;
    }
    n
}

/// The end of the key of a word that ends at byte end of s: with a dot after it and the letter after that dot if one
/// follows, unless that letter starts a glued word (see key_start), else with an apostrophe (see key_start) or hyphen
/// right after it.
fn key_end(s: &str, end: usize, apostrophe: bool) -> usize {
    match s[end..].strip_prefix('.') {
        Some(x) if glued(x) => end + 1,
        Some(x) => end + 1 + x.chars().next().filter(|c| c.is_alphabetic()).map_or(0, char::len_utf8),
        None => {
            let edge = |c: &char| apostrophe && is_edge_apostrophe(*c) || is_hyphen(*c);
            end + s[end..].chars().next().filter(edge).map_or(0, char::len_utf8)
        }
    }
}

/// The end of the address, markdown image, character reference or HTML tag that starts at byte i of s, if one does. run holds
/// the end of the last run of e-mail characters and its address end, so a run is scanned once for all its starts.
fn address_end(s: &str, i: usize, run: &mut (usize, Option<usize>)) -> Option<usize> {
    let rest = &s[i..];
    // A markdown image ![alt](target) within 512 characters of one line.
    if s[..i].ends_with("![") {
        let near = &rest[..rest.char_indices().nth(512).map_or(rest.len(), |x| x.0)];
        if let Some(a) = near.find([']', '\n']).filter(|&a| near[a..].starts_with("]("))
            && let Some(b) = near[a..].find([')', '\n']).filter(|&b| near[a + b..].starts_with(')'))
        {
            return Some(i + a + b + 1);
        }
    }
    // A character reference after & (lower case, &amp;) or &# (&#39;).
    if s[..i].ends_with('&') || s[..i].ends_with("&#") {
        let n = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
        if (2..=8).contains(&n)
            && rest[n..].starts_with(';')
            && (s[..i].ends_with('#') || !rest[..n].contains(|c: char| c.is_ascii_uppercase()))
        {
            return Some(i + n + 1);
        }
    }
    // An HTML tag after < or </: a name of ASCII letters and digits, then >, /> or attributes with = up to > on the
    // same line within 512 characters (<i>, <br/>, <a href="x">, </B>).
    if (s[..i].ends_with('<') || s[..i].ends_with("</")) && rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
        let n = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
        // A name longer than the 512 characters looked at leaves nothing near. It is too long for a tag anyway.
        let near = rest.get(n..rest.char_indices().nth(512).map_or(rest.len(), |x| x.0)).unwrap_or("");
        let end = match near.chars().next() {
            Some('>') => Some(0),
            Some('/') if near.starts_with("/>") => Some(1),
            Some(c) if c.is_whitespace() => {
                near.find(['>', '<', '\n']).filter(|&e| near[e..].starts_with('>') && near[..e].contains('='))
            }
            _ => None,
        };
        if n <= 10
            && let Some(e) = end
        {
            return Some(i + n + e + 1);
        }
    }
    // An address starts after a character that is not a letter.
    if s[..i].chars().next_back().is_some_and(is_letter) {
        return None;
    }
    let stop = |c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '»' | '”');
    let starts = |p: &str| rest.as_bytes().get(..p.len()).is_some_and(|b| b.eq_ignore_ascii_case(p.as_bytes()));
    // A web address runs from http://, https:// or www. up to whitespace or a closing bracket or quote.
    if starts("http://") || starts("https://") || starts("www.") {
        return Some(i + rest.find(stop).unwrap_or(rest.len()));
    }
    // An e-mail address: letters, digits and . _ % + - with one @, and a dot in the part after it.
    if run.0 <= i {
        let part = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-');
        let end = i + rest.find(|c: char| !part(c)).unwrap_or(rest.len());
        let host = s[end..].strip_prefix('@').map(|domain| {
            let n = domain.find(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-'))).unwrap_or(domain.len());
            domain[..n].trim_end_matches('.')
        });
        *run = (
            end,
            host.filter(|h| {
                h.contains('.') && h.rsplit('.').next().is_some_and(|x| x.chars().any(char::is_alphabetic))
            })
            .map(|h| end + 1 + h.len()),
        );
    }
    run.1.filter(|_| run.0 > i)
}

/// One word of a text: byte offsets start..end and character offsets char_start..char_end.
#[derive(Clone, Copy)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub char_start: usize,
    pub char_end: usize,
    /// The byte range of the key (see Token::key).
    key_start: usize,
    key_end: usize,
    /// Whether the word is in capitals on a line in capitals, and whether it is on such a line (see mark_capitals).
    caps: bool,
    line: bool,
}

impl Token {
    /// The string that is read and cached for this token, read back by word.rs (word, edged) and context.rs
    /// (lower_key). It is the word with the marks around it that change its reading, in this order:
    /// - CAPS, for a word in capitals on a line in capitals (mark_capitals). No text has it, since no mark is CAPS.
    /// - At the start, one of (key_start, unit_start): a dot for the later piece of a chain (.Ing. of Dipl.Ing.), an
    ///   apostrophe (’tis, 'n'), or for a unit symbol the whitespace, /, ° or ordinal dot before it (" m" of 12 m,
    ///   "/h" of km/h, °C, ".ª" of 1.ª).
    /// - The word itself.
    /// - At the end (key_end): a dot and the letter after it (Dipl.I of Dipl.Ing.), a dot (usw., St. of St.Gallen),
    ///   or an apostrophe, accent or hyphen (dogs', l´, F- of F-16).
    ///
    /// So word can leave abbreviations unread, look up clitics and read unit symbols.
    fn key<'a>(&self, s: &'a str) -> Cow<'a, str> {
        let k = &s[self.key_start..self.key_end];
        if self.caps { Cow::Owned(format!("{CAPS}{k}")) } else { Cow::Borrowed(k) }
    }
}

/// Whether the word w has two or more letters, all capitals.
fn capitals(w: &str) -> bool {
    w.chars().filter(|c| c.is_alphabetic()).count() >= 2
        && w.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase)
}

/// Mark the words in capitals (see capitals) of each line of s on which at least half of the letters are capitals
/// and at least two words are in capitals (headlines, text typed in capitals). tokens are the words of s in order.
fn mark_capitals(s: &str, tokens: &mut [Token]) {
    let (mut i, mut a) = (0, 0);
    for line in s.split_inclusive(|c| line_breaks(c, false) > 0) {
        let b = a + line.len();
        let j = i + tokens[i..].iter().take_while(|t| t.start < b).count();
        if tokens[i..j].iter().filter(|t| capitals(&s[t.start..t.end])).count() >= 2 {
            let (letters, upper) = line
                .chars()
                .filter(|c| c.is_alphabetic())
                .fold((0, 0), |(n, u), c| (n + 1, u + usize::from(c.is_uppercase())));
            if 2 * upper >= letters {
                for t in &mut tokens[i..j] {
                    (t.caps, t.line) = (capitals(&s[t.start..t.end]), true);
                }
            }
        }
        (i, a) = (j, b);
    }
}

/// The parts of a run of letters joined in camel case, as character ranges cut before each capital between two
/// lower-case letters (OlafScholz, realDonaldTrump, not BioNTech), if there is such a cut and every part has three or
/// more letters.
fn camel_cuts(run: &str) -> Option<Vec<(usize, usize)>> {
    let cs: Vec<char> = run.chars().collect();
    let mut cuts: Vec<usize> = (1..cs.len())
        .filter(|&k| {
            cs[k - 1].is_lowercase() && cs[k].is_uppercase() && cs.get(k + 1).is_some_and(|c| c.is_lowercase())
        })
        .collect();
    cuts.insert(0, 0);
    cuts.push(cs.len());
    let parts: Vec<(usize, usize)> = cuts.windows(2).map(|w| (w[0], w[1])).collect();
    (parts.len() > 1 && cs.iter().all(|c| c.is_alphabetic()) && parts.iter().all(|(a, b)| b - a >= 3)).then_some(parts)
}

/// Scan s for words and return their tokens in order. A word starts at an alphanumeric character. Addresses are
/// skipped (address_end), lines in capitals marked (mark_capitals) and dotted chains merged (chains). The other rules
/// are at their lines.
fn scan(s: &str, lang: &Language) -> Vec<Token> {
    // A letter of a script outside lang.scripts (Unicode Script property, µ is Common) that is not a letter of the
    // alphabet (ー is Common). The modifier letters ʻ ʾ ʿ of transliterated names count as letters.
    let foreign = |c: char| {
        c.is_alphabetic()
            && !is_combining_mark(c)
            && !is_apostrophe(c)
            && !matches!(c, 'ʻ' | 'ʾ' | 'ʿ')
            && !lang.scripts.contains(&c.script())
            && !lang.crf.index.contains_key(&c)
    };
    let (chain_keys, ending_marks, apostrophe) = (&lang.chain_keys, &lang.ending_marks, lang.crf.spelling.apostrophe);
    let mut out = vec![];
    let mut it = s.char_indices().peekable();
    let (mut ci, mut memo) = (0, (0, None));
    while let Some((i, c)) = it.next() {
        if !c.is_alphanumeric() {
            ci += 1;
            continue;
        }
        if let Some(e) = address_end(s, i, &mut memo) {
            ci += 1;
            while it.peek().is_some_and(|&(j, _)| j < e) {
                it.next();
                ci += 1;
            }
            continue;
        }
        let (start, char_start) = (i, ci);
        let (mut end, mut char_end, mut unread) = (i + c.len_utf8(), ci + 1, c.is_numeric() || foreign(c));
        let mut piece = start;
        loop {
            while let Some(&(j, d)) = it.peek() {
                if !is_letter(d) {
                    break;
                }
                unread |= d.is_numeric() || foreign(d);
                it.next();
                end = j + d.len_utf8();
                char_end += 1;
            }
            let clitic = |j: usize| {
                let rest = &s[j..];
                let n = rest.find(|c: char| !is_letter(c)).unwrap_or(rest.len());
                (1..=2).contains(&rest[..n].chars().count())
            };
            // An apostrophe (where the language writes them), hyphen or joiner joins two runs. An accent typed for an
            // apostrophe joins only after or before a run of one or two letters (l´air, gibt´s, don´t, we´re), because
            // it also stands between two words by mistake. A mark of joined_endings joins where Language::joined says
            // so (Kolleg*innen, eine:n).
            match it.peek() {
                Some(&(j, d))
                    if apostrophe
                        && (is_apostrophe(d)
                            || is_edge_apostrophe(d)
                                && (clitic(j + d.len_utf8()) || s[piece..j].chars().count() <= 2))
                        || is_hyphen(d)
                        || joiner(d)
                        || lang.joined(s, j) =>
                {
                    match s[j + d.len_utf8()..].chars().next() {
                        Some(e) if e.is_alphanumeric() => {
                            it.next();
                            end = j + d.len_utf8();
                            char_end += 1;
                            piece = end;
                        }
                        _ => break,
                    }
                }
                _ => break,
            }
        }
        ci = char_end;
        if char_end - char_start > LONG {
            continue;
        }
        if char_end - char_start == 1
            && s[start..end].chars().all(char::is_uppercase)
            && s[end..].starts_with(
                |c| matches!(c, '$' | '¢'..='¥' | '฿' | '₠'..='⃀' | '﹩' | '＄' | '￠' | '￡' | '￥' | '￦'),
            )
        {
            continue;
        }
        // Of a word with a numeral or a foreign letter only the hyphen parts without one are kept, each a word whose
        // key keeps the hyphen next to it (26-Jährige gives -Jährige, F-16 gives F-, β-lactam gives -lactam). Each
        // part is also cut where a run of numerals and foreign letters meets a run of the alphabet's letters whose
        // letter at the meeting has no case, and those runs are kept too (2022년 gives 년, LG전자 gives 전자). A cased
        // letter glued to a numeral is part of a code or an ending of the numeral (CO2, 1960ern, 20th, 2e).
        if unread {
            // The run a.. so far: whether it holds a numeral or foreign letter (None while empty), and whether a
            // hyphen comes right before it. prev is the character before d.
            let (mut a, mut ca, mut held, mut hyphen, mut prev) = (start, char_start, None, false, '-');
            for (q, (j, d)) in s[start..end].char_indices().map(|(j, d)| (start + j, d)).chain([(end, '-')]).enumerate()
            {
                let unread = d.is_numeric() || foreign(d);
                let letter = if unread { prev } else { d };
                prev = d;
                let caseless = letter.is_alphabetic() && !letter.is_lowercase() && !letter.is_uppercase();
                if !is_hyphen(d) && (held.is_none_or(|h| h == unread) || !caseless) {
                    held = Some(held == Some(true) || unread);
                    continue;
                }
                if held == Some(false) && s[a..j].starts_with(char::is_alphabetic) {
                    let ks = if hyphen {
                        a - s[..a].chars().next_back().map_or(0, char::len_utf8)
                    } else if a == start {
                        key_start(s, a, apostrophe)
                    } else {
                        a
                    };
                    let ke = if !is_hyphen(d) {
                        j
                    } else if j < end {
                        j + d.len_utf8()
                    } else {
                        key_end(s, j, apostrophe)
                    };
                    out.push(Token {
                        start: a,
                        end: j,
                        char_start: ca,
                        char_end: char_start + q,
                        key_start: ks,
                        key_end: ke,
                        caps: false,
                        line: false,
                    });
                }
                (a, ca, held, hyphen) = if is_hyphen(d) {
                    (j + d.len_utf8(), char_start + q + 1, None, true)
                } else {
                    (j, char_start + q, Some(unread), false)
                };
            }
            continue;
        }
        // One letter with °, .º or .ª that the exception list holds as one chain key takes the mark in (N°, n.º).
        let mark = ["°", ".º", ".ª"]
            .into_iter()
            .find(|m| s[end..].starts_with(m) && !s[end + m.len()..].starts_with(char::is_alphabetic))
            .filter(|m| {
                let k = format!("{}{m}", &s[start..end]);
                chain_keys.contains(&k) || lower_first(&k).is_some_and(|x| chain_keys.contains(&x))
            });
        if char_end - char_start == 1
            && let Some(m) = mark
        {
            let n = m.chars().count();
            for _ in 0..n {
                it.next();
            }
            (end, char_end, ci) = (end + m.len(), char_end + n, char_end + n);
        }
        // A run after a mark of ending_marks that follows a letter is an ending, not a word, if it is lower case or in
        // capitals after a capital (French inclusive writing: lecteur·rice·s, TOU·TE·S).
        let ending_mark = s[..start].chars().next_back().filter(|c| ending_marks.contains(c));
        let prev = ending_mark.and_then(|m| s[..start - m.len_utf8()].chars().next_back());
        let word = &s[start..end];
        let ending = !word.chars().any(char::is_uppercase)
            || prev.is_some_and(char::is_uppercase) && word.chars().all(|c| !c.is_lowercase());
        if prev.is_some_and(is_letter) && ending {
            continue;
        }
        // So is a run of one to three lower-case letters in brackets right after two letters, or right after such
        // brackets (objet(s), étudiant(e)s, Student(inn)en, but PC(USA), f(x)).
        let short = |w: &str| w.chars().count() <= 3 && w.chars().all(char::is_lowercase);
        let open = |i: usize| {
            s[..i].strip_suffix('(').is_some_and(|b| b.chars().rev().take_while(|c| c.is_alphabetic()).count() >= 2)
        };
        let after = s[..start].strip_suffix(')').is_some_and(|b| {
            let inner = &b[b.trim_end_matches(is_letter).len()..];
            !inner.is_empty() && short(inner) && open(b.len() - inner.len())
        });
        if short(word) && (open(start) && s[end..].starts_with(')') || after) {
            continue;
        }
        // A word after # or @ in camel case is read as its parts (camel_cuts), unless the exception list holds it.
        let held = |w: &str| lang.exceptions.contains_key(w) || lang.exceptions.contains_key(&w.to_lowercase());
        if matches!(s[..start].chars().next_back(), Some('#' | '@'))
            && !held(word)
            && let Some(cuts) = camel_cuts(word)
        {
            for (a, b) in cuts {
                let (pa, pb) = (
                    start + word.char_indices().nth(a).map_or(word.len(), |x| x.0),
                    start + word.char_indices().nth(b).map_or(word.len(), |x| x.0),
                );
                out.push(Token {
                    start: pa,
                    end: pb,
                    char_start: char_start + a,
                    char_end: char_start + b,
                    key_start: pa,
                    key_end: pb,
                    caps: false,
                    line: false,
                });
            }
            continue;
        }
        // A unit symbol, one letter or two or three lower-case letters without a vowel letter, takes the mark before
        // it into its key (unit_start). The word is tested in the model's form, so in NFD a Hangul syllable after a
        // number (3 개) is two or three letters and stays a word. The letters are counted as they come, so no string
        // is made.
        let sp = &lang.crf.spelling;
        let unit = |cs: &mut dyn Iterator<Item = char>| {
            let (mut n, mut plain) = (0, true);
            for c in cs.take(4) {
                n += 1;
                plain &= c.is_lowercase() && !sp.vowel_letters.contains(&c);
            }
            n == 1 || n <= 3 && plain
        };
        let ks = match key_start(s, start, apostrophe) {
            k if k == start
                && match sp.form {
                    Form::Nfc => unit(&mut word.nfc()),
                    Form::Nfd => unit(&mut word.nfd()),
                } =>
            {
                unit_start(s, start)
            }
            k => k,
        };
        out.push(Token {
            start,
            end,
            char_start,
            char_end,
            key_start: ks,
            key_end: key_end(s, end, apostrophe),
            caps: false,
            line: false,
        });
    }
    mark_capitals(s, &mut out);
    // A word of two capitals that word.rs would spell although the list holds it in lower case (Language::spelled_caps)
    // is read as on a line in capitals, so as that word, next to another word in capitals with only whitespace between
    // (CAPO DI LEUCA, but l'AI, iPhone SE).
    for i in 0..out.len() {
        let t = out[i];
        if t.caps || t.end - t.start > 4 || !lang.spelled_caps(&s[t.start..t.end]) {
            continue;
        }
        // Whether the word other, with the gap between the two, is such a neighbour.
        let next_to =
            |other: &Token, gap: &str| capitals(&s[other.start..other.end]) && gap.chars().all(char::is_whitespace);
        if i > 0 && next_to(&out[i - 1], &s[out[i - 1].end..t.start])
            || out.get(i + 1).is_some_and(|n| next_to(n, &s[t.end..n.start]))
        {
            out[i].caps = true;
        }
    }
    chains(s, out, lang)
}

/// Merge the longest chain of 2 to 4 dotted pieces that the exception list holds as one key (z.B., z. B., e.g.,
/// a. m., J.-C.) into one token. A piece is a word of at most 4 letters right before a dot.
fn chains(s: &str, tokens: Vec<Token>, lang: &Language) -> Vec<Token> {
    let piece = |t: &Token| {
        t.char_end - t.char_start <= 4
            && s[t.start..t.end].chars().all(char::is_alphabetic)
            && s[t.end..].starts_with('.')
    };
    let keys = &lang.chain_keys;
    // The key is the chain without its spaces, matched as written, on a line in capitals in any case (E.G., U. A.,
    // AV. J.-C.), and with its first letter lower-cased (E.g., Z. B.).
    let held = |k: &String, i: usize| {
        keys.contains(k)
            || tokens[i].line && lang.chain_caps.contains_key(&k.to_uppercase())
            || lower_first(k).is_some_and(|x| keys.contains(&x))
    };
    let touch = |a: usize, b: usize| {
        b < tokens.len() && piece(&tokens[a]) && piece(&tokens[b]) && tokens[b].start == tokens[a].end + 1
    };
    let (mut out, mut i) = (Vec::with_capacity(tokens.len()), 0);
    while i < tokens.len() {
        let (mut key, mut held_at, mut j) = (String::new(), None, i);
        while j < tokens.len() && j - i < 4 && piece(&tokens[j]) {
            if j > i {
                // Pieces are joined by nothing, a hyphen or one whitespace character that is not a line break.
                let gap = &s[tokens[j - 1].end + 1..tokens[j].start];
                let mut g = gap.chars();
                let space = g.next().is_some_and(|c| c.is_whitespace() && breaks(gap) == 0) && g.next().is_none();
                if !(gap.is_empty() || gap == "-" || space) {
                    break;
                }
                key.push_str(if gap == "-" { "-" } else { "" });
            }
            key.push_str(&s[tokens[j].start..tokens[j].end]);
            key.push('.');
            if j > i && held(&key, i) {
                held_at = Some(j);
            }
            j += 1;
        }
        // A chain of 2 or more single capitals that no other piece touches (F.B.I., J.R.R.) is merged too, and read as
        // its letters without the dots (word.rs). Other chains not held stay apart (a.a.O.).
        let capital = |t: &Token| {
            let mut c = s[t.start..t.end].chars();
            c.next().is_some_and(char::is_uppercase) && c.next().is_none()
        };
        let mut k = i;
        while k + 1 < tokens.len() && capital(&tokens[k]) && capital(&tokens[k + 1]) && touch(k, k + 1) {
            k += 1;
        }
        let capitals = (k > i && capital(&tokens[i]) && !(i > 0 && touch(i - 1, i)) && !touch(k, k + 1)).then_some(k);
        // A chain that a piece touches without a gap, before or after, is part of a longer one (S.A. in U.S.A.).
        match held_at.filter(|&j| !(i > 0 && touch(i - 1, i)) && !touch(j, j + 1)).or(capitals) {
            Some(j) => {
                let (a, b) = (tokens[i], tokens[j]);
                out.push(Token {
                    start: a.start,
                    end: b.end,
                    char_start: a.char_start,
                    char_end: b.char_end,
                    key_start: a.start,
                    key_end: b.end + 1,
                    caps: a.line,
                    line: a.line,
                });
                i = j + 1;
            }
            None => {
                out.push(tokens[i]);
                i += 1;
            }
        }
    }
    out
}

/// A reading in one shared allocation: the phones as one UTF-8 string, which is also the ipa string, then one
/// character per phone whose code is the byte length of the phone, then one character whose code is the byte
/// length of the ipa string. A word without phones has no reading.
#[derive(Clone)]
pub struct Packed(Arc<str>);

impl std::fmt::Debug for Packed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Packed").field(&self.ipa()).finish()
    }
}

impl Packed {
    pub(crate) fn new(phones: &[String]) -> Packed {
        let mut s = phones.concat();
        let n = s.len();
        s.extend(phones.iter().map(|x| x.len()).chain([n]).map(|n| char::from_u32(n as u32).unwrap()));
        Packed(s.into())
    }

    pub fn is_empty(&self) -> bool {
        self.0.len() == 1
    }

    pub fn ipa(&self) -> &str {
        &self.0[..self.0.chars().next_back().unwrap() as usize]
    }

    pub fn phones(&self) -> Vec<&str> {
        let (s, mut at) = (self.ipa(), 0);
        let mut lens = self.0[s.len()..].chars();
        lens.next_back();
        lens.map(|l| {
            at += l as usize;
            &s[at - l as usize..at]
        })
        .collect()
    }
}

/// A cache entry: the reading, its set bits as (target, next) (Language::bits), and whether it takes in the dot at the
/// end of its key (dot).
pub struct Slot {
    reading: Packed,
    bits: (u64, u64),
    dot: bool,
}

/// Whether the reading r of cache key w takes in the dot at the end of w (Language::takes_dot).
fn dot(lang: &Language, w: &str, r: &Packed) -> bool {
    w.ends_with('.') && !r.is_empty() && lang.takes_dot(w)
}

/// The end of a word that ends at byte end of s, past the dot after it if its reading takes that dot in (takes), so ipa
/// drops the dot and read counts it in the word. Such a dot is an abbreviation's (Dr. Müller), not a sentence end. It
/// stays at the end of the text or a line, where the abbreviation may end a sentence (Er ist Dr.), and before a letter
/// (St.Gallen, U.S.A.Then).
fn past_dot(s: &str, end: usize, takes: bool) -> usize {
    if !takes || s[end + 1..].starts_with(is_letter) {
        return end;
    }
    let tail = s[end + 1..].trim_start_matches(|c: char| c.is_whitespace() && line_breaks(c, false) == 0);
    if tail.chars().next().is_none_or(|c| line_breaks(c, false) > 0) { end } else { end + 1 }
}

/// The line breaks c adds, given whether the character before was \r (cr). \r\n counts once, a paragraph separator
/// twice.
fn line_breaks(c: char, cr: bool) -> usize {
    match c {
        '\n' if cr => 0,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' => 1,
        '\u{2029}' => 2,
        _ => 0,
    }
}

fn breaks(gap: &str) -> usize {
    let (mut n, mut cr) = (0, false);
    for c in gap.chars() {
        n += line_breaks(c, cr);
        cr = c == '\r';
    }
    n
}

/// Whether a context rule bridges the text between two words: whitespace with at most one line break (so hard-wrapped
/// prose keeps its liaisons), joiners, and opening quotes after the whitespace (les « experts », the "image").
fn clean(gap: &str) -> bool {
    !gap.starts_with(opening) && gap.chars().all(|c| c.is_whitespace() || opening(c) || joiner(c)) && breaks(gap) <= 1
}

/// The opening quotes that a context rule bridges (see clean).
fn opening(c: char) -> bool {
    matches!(c, '«' | '“' | '"' | '‘')
}

/// A word the walk holds back until its next word is known: the caller's index, its bytes start..end, cache key,
/// reading and target bits, the end byte and target bits of the word before it, None at the start of the text, and
/// the phones that word gives it as its first phone (Action::Pair).
#[derive(Clone)]
pub struct Held<'a> {
    pub k: usize,
    pub start: usize,
    pub end: usize,
    key: &'a str,
    pub r: &'a Packed,
    target: u64,
    prev: Option<(usize, u64)>,
    onset: Option<Packed>,
}

/// The walk over the words of a text. Only a word with a context bit of the gate, or with a new onset from the word
/// before, is held back until its next word is known, because only such a word can change. Every other word keeps its
/// own reading at once.
#[derive(Clone)]
pub struct Walk<'a> {
    lang: &'a Language,
    /// The end byte and target bits of the last pushed word, bits 0 if it has no reading, None before the first word.
    last: Option<(usize, u64)>,
    held: Option<Held<'a>>,
}

impl<'a> Walk<'a> {
    pub fn new(lang: &'a Language) -> Self {
        Walk { lang, last: None, held: None }
    }

    /// Push the next word of s: the caller's index k, bytes start..end, cache key key, reading r and bits as
    /// (target, next). Return the word held before it with its reading in context (None: its own), if any, and whether
    /// the pushed word is held now.
    #[inline]
    pub fn push(
        &mut self,
        s: &str,
        k: usize,
        (start, end): (usize, usize),
        key: &'a str,
        r: &'a Packed,
        (target, next): (u64, u64),
    ) -> (Option<(Held<'a>, Option<Packed>)>, bool) {
        // The held word sees the pushed word only if it has a reading and the gap is clean, else its chain ends. Its
        // bits as the prev word, and those of a word with a new onset as the target, follow the reading it takes
        // (Korean: a one-phone word with a new onset has a new last phone).
        let (out, onset) = match self.held.take() {
            Some(h) => {
                let (reading, onset) =
                    self.take(s, &h, (!r.is_empty() && clean(&s[h.end..start])).then_some((key, next, r)));
                if let Some(x) = &reading {
                    self.last = Some((h.end, self.lang.bits(h.key, x).0));
                }
                (Some((h, reading)), onset)
            }
            None => (None, None),
        };
        let target = match onset.as_ref().and_then(|to| Context::rewrite(r, to, false)) {
            Some(x) => self.lang.bits(key, &x).0,
            None => target,
        };
        let hold = target & self.lang.context.gate != 0 || onset.is_some();
        if hold {
            self.held = Some(Held { k, start, end, key, r, target, prev: self.last, onset });
        }
        self.last = Some((end, target));
        (out, hold)
    }

    /// The reading of the held word h before the next word with cache key, next bits and reading, or where the chain
    /// ends (None): its form, then the onset from the word before, then its pair map, None if none changes it. Also
    /// the phones h gives the next word as its first phone.
    fn take(&self, s: &str, h: &Held<'a>, next: Option<(&str, u64, &Packed)>) -> (Option<Packed>, Option<Packed>) {
        let c = &self.lang.context;
        let action = self.decide(s, h, next.map(|(key, bits, _)| (key, bits)));
        let mut reading = match action {
            Some(Action::Form(f)) => match self.lang.take(h.key, h.r, f) {
                Take::Keep => None,
                t => Some(t.apply(h.r)),
            },
            _ => None,
        };
        if let Some(to) = &h.onset {
            reading = Context::rewrite(reading.as_ref().unwrap_or(h.r), to, false).or(reading);
        }
        // The new last phone of h and first phone of the next word. A pair that would leave h no phone does not apply.
        let r = reading.as_ref().unwrap_or(h.r);
        let (last, first) = (Context::edge(r, true), next.and_then(|(_, _, n)| Context::edge(n, false)));
        let pair = match action {
            Some(Action::Pair(m)) => last.zip(first).and_then(|(a, b)| c.pairs[m].get(&format!("{a} {b}"))),
            _ => None,
        };
        match pair.and_then(|(x, y)| Some((Context::rewrite(r, x, true)?, y))) {
            Some((x, y)) => (Some(x), Some(y.clone())),
            None => (reading, None),
        }
    }

    /// The action of the first rule that matches the held word h (Context::decide), a phrase first (Language::phrase).
    fn decide(&self, s: &str, h: &Held<'a>, next: Option<(&str, u64)>) -> Option<Action> {
        // prev is the word before if it has a reading and its gap is clean, else a number right before (NUMBER), else
        // a sentence start (START) if no word is before, the gap holds a blank line, or it holds . ! ? … and the word
        // is not a lower-case word right after the mark and whitespace (U.S. that).
        let prev = match h.prev {
            Some((e, b)) if b != 0 && clean(&s[e..h.start]) => Prev::Word(b),
            _ if number(s, h.start) => Prev::Number,
            Some((e, _))
                if (!s[e..h.start].contains(['.', '!', '?', '…'])
                    || s[h.start..].starts_with(char::is_lowercase)
                        && s[e..h.start].trim_end().ends_with(['.', '!', '?', '…']))
                    && breaks(&s[e..h.start]) < 2 =>
            {
                Prev::Other
            }
            _ => Prev::Start,
        };
        // A phrase (Language::phrase) goes before the rules (Context::decide).
        if h.target & self.lang.context.phrase_bit != 0 && next.is_some_and(|(key, _)| self.lang.phrase(h.key, key)) {
            return Some(Action::Form(0));
        }
        let rest = s[h.end..].trim_start();
        // A straight quote or ’ before a letter opens a quote (that "the) and is no stop. A blank line is a stop, as
        // long texts are cut into chunks there (chunk).
        let stop = rest.is_empty()
            || breaks(&s[h.end..s.len() - rest.len()]) >= 2
            || rest.starts_with(['.', '!', '?', '…', ';', ':', ')', ']', '”', '»'])
            || rest.strip_prefix(['"', '’']).is_some_and(|r| !r.starts_with(char::is_alphanumeric));
        self.lang.context.decide(prev, h.target, next.map(|x| x.1), stop, Gap::Space)
    }

    /// The word still held at the end of the text s, with its reading where the chain ends (see push).
    pub fn finish(&mut self, s: &str) -> Option<(Held<'a>, Option<Packed>)> {
        let h = self.held.take()?;
        let (reading, _) = self.take(s, &h, None);
        Some((h, reading))
    }
}

/// Whether a number stands right before byte start of s (10:30 am, 8.am, -5 m, 4x100 m, not MP3 am, COVID-19 am or
/// U-46 s). The gap is whitespace, joiners or dots without a blank line, the number a run of letters, digits and -.
fn number(s: &str, start: usize) -> bool {
    let before = s[..start].trim_end_matches(|c: char| c.is_whitespace() || c == '.' || joiner(c));
    let (gap, run) = (
        &s[before.len()..start],
        before[before.trim_end_matches(|c: char| c.is_alphanumeric() || c == '-').len()..].trim_start_matches('-'),
    );
    !gap.is_empty()
        && breaks(gap) < 2
        // A dot followed by whitespace ends a sentence (Fin 2023. Est).
        && !gap.split_once('.').is_some_and(|(_, x)| x.contains(char::is_whitespace))
        // After any leading -, the run starts and ends with a digit.
        && run.ends_with(char::is_numeric)
        && run.starts_with(char::is_numeric)
}

/// The readings of one key for read, each with its probability and set bits, the pick first (dist.rs Dist), as
/// Language::spread gives them with n.
type Readings = Arc<[(Packed, f64, (u64, u64))]>;

/// Cache key to reading and set bits (words, for ipa and the context walk), and cache key to n and its readings for
/// read with k = n (spreads). Behind read-write locks, so Core can stay frozen and calls on several threads look words
/// up at the same time.
#[derive(Default)]
pub struct Cache {
    words: RwLock<FxHashMap<Box<str>, Slot>>,
    spreads: RwLock<FxHashMap<Box<str>, (usize, Readings)>>,
}

/// Empty m if it holds more than cap words.
fn trim<V>(m: &RwLock<FxHashMap<Box<str>, V>>, cap: usize) {
    if m.read().unwrap_or_else(PoisonError::into_inner).len() > cap {
        let mut c = m.write().unwrap_or_else(PoisonError::into_inner);
        if c.len() > cap {
            *c = FxHashMap::default();
        }
    }
}

impl Cache {
    /// Empty the cache without freeing its entries. Called only for a cache inherited through fork (Core::drop).
    /// Freeing would walk every entry and write to every Arc count, so the child would copy the parent's shared
    /// pages (copy on write). get_mut takes no lock, so a lock the parent held at the fork does not matter.
    pub fn forget(&mut self) {
        std::mem::forget(std::mem::take(self.words.get_mut().unwrap_or_else(PoisonError::into_inner)));
        std::mem::forget(std::mem::take(self.spreads.get_mut().unwrap_or_else(PoisonError::into_inner)));
    }
}

/// One reading of a word in context with its probability.
#[derive(Clone, Debug)]
pub struct Reading {
    packed: Packed,
    /// The probability of the reading under the model, 1 when no model chose anything.
    pub p: f64,
}

impl Reading {
    /// The reading as one IPA string.
    pub fn ipa(&self) -> &str {
        self.packed.ipa()
    }

    /// The reading, one item per sound. ˈ is an item of its own.
    pub fn phones(&self) -> Vec<&str> {
        self.packed.phones()
    }
}

/// One word of a text read by Reader::read.
#[derive(Clone, Debug)]
pub struct Word {
    /// The first byte of the word in the text.
    pub start: usize,
    /// The byte after the word, after its dot if ipa drops that dot (an abbreviation inside a sentence, Dr. Müller).
    pub end: usize,
    /// The reading ipa gives.
    pub reading: Reading,
    /// The other readings, most probable first.
    pub alternatives: Vec<Reading>,
}

/// Read the words of s with at most k readings each (Reader::read). A word that has no reading is left out.
///
/// Each distinct key is read once with Language::spread. The context walk runs over the picks, as ipa does. Each other
/// reading of a word is pushed into a copy of the walk as it stands before that word, then the next word's pick, which
/// gives that reading in context with every other word at its pick. Readings that become the same add up.
pub fn read_words(cache: &Cache, lang: &Language, s: &str, k: usize) -> Vec<Word> {
    let tokens = scan(s, lang);
    let keys: Vec<Cow<str>> = tokens.iter().map(|t| t.key(s)).collect();
    // A word holds up to k readings, so the spreads hold about as many readings as the words of ipa.
    trim(&cache.spreads, CAP / k);
    let guard = cache.spreads.read().unwrap_or_else(PoisonError::into_inner);
    let mut seen: FxHashMap<&str, u32> = FxHashMap::default();
    let mut have: Vec<Option<Readings>> = vec![];
    let mut missing: Vec<(u32, &str)> = vec![];
    let mut ids: Vec<u32> = Vec::with_capacity(tokens.len());
    for w in &keys {
        let w: &str = w;
        ids.push(*seen.entry(w).or_insert_with(|| {
            let e = guard.get(w).filter(|e| e.0 == k).map(|e| e.1.clone());
            if e.is_none() {
                missing.push((have.len() as u32, w));
            }
            have.push(e);
            have.len() as u32 - 1
        }));
    }
    drop(guard);
    if !missing.is_empty() {
        let got = map((missing.len() >= PAR).then(pool).flatten(), &missing, |&(_, w)| {
            let readings = lang.spread(w, k).0.into_iter().map(|(r, p)| {
                let b = lang.bits(w, &r);
                (r, p, b)
            });
            readings.collect::<Readings>()
        });
        // The pick is the reading ipa gives, so ipa finds these words in its own map too.
        trim(&cache.words, CAP);
        let mut words = cache.words.write().unwrap_or_else(PoisonError::into_inner);
        for (&(_, w), e) in missing.iter().zip(&got) {
            words.entry(w.into()).or_insert_with(|| Slot {
                reading: e[0].0.clone(),
                bits: e[0].2,
                dot: dot(lang, w, &e[0].0),
            });
        }
        drop(words);
        let mut guard = cache.spreads.write().unwrap_or_else(PoisonError::into_inner);
        for (&(id, w), e) in missing.iter().zip(got) {
            guard.insert(w.into(), (k, Readings::clone(&e)));
            have[id as usize] = Some(e);
        }
    }
    let have: Vec<Readings> = have.into_iter().map(|e| e.unwrap()).collect();
    let pick = |j: usize| &have[ids[j] as usize][0];
    // The pick of each word, or of an ending written apart its form after the word before (apart).
    let picks: Vec<(&Packed, (u64, u64))> = (0..tokens.len())
        .map(|j| {
            let before = j.checked_sub(1).map(|i| (tokens[i].key_end, &pick(i).0));
            match apart(lang, s, &tokens[j], &keys[j], before) {
                Some(r) => (r, lang.bits(&keys[j], r)),
                None => (&pick(j).0, pick(j).2),
            }
        })
        .collect();
    let span = |j: usize| (tokens[j].start, tokens[j].end);
    let mut ctx: Vec<Option<Packed>> = vec![None; tokens.len()];
    let mut others: Vec<Vec<(Packed, f64)>> = vec![vec![]; tokens.len()];
    let mut walk = Walk::new(lang);
    for j in 0..tokens.len() {
        for (a, p, bits) in have[ids[j] as usize].iter().skip(1) {
            let mut fork = walk.clone();
            let (_, hold) = fork.push(s, j, span(j), &keys[j], a, *bits);
            let r = match (hold, j + 1 < tokens.len()) {
                (false, _) => None,
                (true, true) => fork.push(s, j + 1, span(j + 1), &keys[j + 1], picks[j + 1].0, picks[j + 1].1).0,
                (true, false) => fork.finish(s),
            };
            others[j].push((r.and_then(|x| x.1).unwrap_or_else(|| a.clone()), *p));
        }
        if let (Some((h, Some(r))), _) = walk.push(s, j, span(j), &keys[j], picks[j].0, picks[j].1) {
            ctx[h.k] = Some(r);
        }
    }
    if let Some((h, Some(r))) = walk.finish(s) {
        ctx[h.k] = Some(r);
    }
    let mut out = vec![];
    for (j, t) in tokens.iter().enumerate() {
        let (own, p) = (picks[j].0, pick(j).1);
        if ctx[j].is_none() && own.is_empty() {
            continue;
        }
        let end = past_dot(s, t.end, ctx[j].is_none() && dot(lang, &keys[j], own));
        let r = ctx[j].take().unwrap_or_else(|| own.clone());
        let mix = std::iter::once((r.clone(), p)).chain(std::mem::take(&mut others[j]));
        // Dist::new puts the pick first.
        let mut readings = Dist::new(r, p, mix, k).0.into_iter().map(|(packed, p)| Reading { packed, p });
        let Some(reading) = readings.next() else { continue };
        out.push(Word { start: t.start, end, reading, alternatives: readings.collect() });
    }
    out
}

/// Byte offsets that cut s into at most n pieces. Each cut is at a line break that ends a blank line, or that follows
/// . ! ? … and whitespace when the next character is no lower-case letter. Such a gap ends every context chain and
/// line, and a sentence starts after it, so the pieces read as the whole text does, lines in capitals too.
fn cuts(s: &str, n: usize) -> Vec<usize> {
    let mut out = vec![0];
    for k in 1..n {
        let from = (s.len() * k / n).max(*out.last().unwrap());
        let start = (from..=s.len()).find(|&i| s.is_char_boundary(i)).unwrap_or(s.len());
        let (mut gap, mut punct, mut lines, mut cr, before_cut) = (false, false, 0, false, out.len());
        for (j, c) in s[start..].char_indices() {
            let i = start + j;
            if !c.is_whitespace() {
                gap = false;
                continue;
            }
            if !gap {
                let before = s[..i].trim_end_matches(char::is_whitespace);
                (gap, punct, lines) = (true, before.ends_with(['.', '!', '?', '…']), breaks(&s[before.len()..i]));
                cr = s[..i].ends_with('\r');
            }
            lines += line_breaks(c, cr);
            cr = c == '\r';
            if c == '\n' && (lines >= 2 || punct && !s[i..].trim_start().starts_with(char::is_lowercase)) {
                out.push(i);
                break;
            }
        }
        if out.len() == before_cut {
            break;
        }
    }
    out.push(s.len());
    out.dedup();
    out
}

/// The reading of token t with cache key key if it is an ending with an apostrophe written apart from the word before
/// it (Language::detached): prev, the end byte of its key and its reading, is separated from the apostrophe by
/// whitespace without a line break (Lockheed 's). The key end is after the dot of a host such as Mr. or U.S., so Mr. 's
/// takes the ending too.
fn apart<'a>(lang: &'a Language, s: &str, t: &Token, key: &str, prev: Option<(usize, &Packed)>) -> Option<&'a Packed> {
    if t.key_start == t.start {
        return None;
    }
    let (end, r) = prev?;
    let gap = s.get(end..t.key_start)?;
    if gap.is_empty() || !gap.chars().all(char::is_whitespace) || breaks(gap) > 0 {
        return None;
    }
    lang.detached(key, r)
}

/// The words of a text and their keys.
type Scanned<'a> = (Vec<Token>, Vec<Cow<'a, str>>);

fn scanned<'a>(s: &'a str, lang: &Language) -> Scanned<'a> {
    let tokens = scan(s, lang);
    let keys = tokens.iter().map(|t| t.key(s)).collect();
    (tokens, keys)
}

/// Replace the words of s, scanned before, by their cached readings in context, or return the words that are not
/// cached yet.
fn chunk<'a>(
    lang: &Language,
    c: &FxHashMap<Box<str>, Slot>,
    s: &'a str,
    (tokens, keys): &Scanned<'a>,
) -> Result<String, FxHashSet<Cow<'a, str>>> {
    let mut out = String::with_capacity(s.len() + s.len() / 2);
    let (mut at, mut missing) = (0, FxHashSet::default());
    let mut walk = Walk::new(lang);
    let mut prev: Option<(usize, &Packed)> = None;
    // Whether a held word with its reading in context r (None: its own) takes in the dot after it. A word that changes
    // in context reads as another word (Lady Di.), so its dot is no abbreviation's.
    let held_dot =
        |h: &Held, r: &Option<Packed>| r.is_none() && h.key.ends_with('.') && c.get(h.key).is_some_and(|e| e.dot);
    for (t, w) in tokens.iter().zip(keys) {
        match c.get(w.as_ref()) {
            Some(e) if missing.is_empty() => {
                let own = apart(lang, s, t, w, prev);
                prev = Some((t.key_end, &e.reading));
                let (r, bits) = own.map_or((&e.reading, e.bits), |r| (r, lang.bits(w, r)));
                let (held, hold) = walk.push(s, 0, (t.start, t.end), w, r, bits);
                if let Some((h, r)) = held {
                    out.push_str(&s[at..h.start]);
                    out.push_str(r.as_ref().unwrap_or(h.r).ipa());
                    at = past_dot(s, h.end, held_dot(&h, &r));
                }
                if !hold && !r.is_empty() {
                    out.push_str(&s[at..t.start]);
                    out.push_str(r.ipa());
                    at = past_dot(s, t.end, e.dot);
                }
            }
            Some(_) => {}
            None => {
                missing.insert(w.clone());
            }
        }
    }
    if !missing.is_empty() {
        return Err(missing);
    }
    if let Some((h, r)) = walk.finish(s) {
        out.push_str(&s[at..h.start]);
        out.push_str(r.as_ref().unwrap_or(h.r).ipa());
        at = past_dot(s, h.end, held_dot(&h, &r));
    }
    out.push_str(&s[at..]);
    Ok(out)
}

/// Reader::ipa: replace each word of s that has a reading by its phone string.
///
/// Each round fills the pieces whose words are all cached, then reads the missing words and stores them. A second
/// round then finishes all pieces, unless the cache was emptied meanwhile by another call.
pub fn ipa(cache: &Cache, lang: &Language, s: &str) -> Vec<String> {
    let pool = (s.len() >= BIG).then(pool).flatten();
    let cut = cuts(s, pool.as_ref().map_or(1, |p| (4 * p.current_num_threads()).max(s.len() / BIG)));
    let mut parts: Vec<Option<String>> = vec![None; cut.len() - 1];
    // A text in one piece is scanned once for both rounds. The pieces of a big text are scanned again in each
    // round, so that the words of only the pieces at work are held.
    let whole = (parts.len() == 1).then(|| scanned(s, lang));
    trim(&cache.words, CAP);
    loop {
        let guard = cache.words.read().unwrap_or_else(PoisonError::into_inner);
        let (c, todo) = (&*guard, (0..parts.len()).filter(|&k| parts[k].is_none()).collect::<Vec<_>>());
        let got: Vec<Result<String, FxHashSet<Cow<str>>>> = map(pool, &todo, |&k| {
            let piece = &s[cut[k]..cut[k + 1]];
            match &whole {
                Some(x) => chunk(lang, c, piece, x),
                None => chunk(lang, c, piece, &scanned(piece, lang)),
            }
        });
        drop(guard);
        let mut sets = vec![];
        for (&k, r) in todo.iter().zip(got) {
            match r {
                Ok(x) => parts[k] = Some(x),
                Err(m) => sets.push(m),
            }
        }
        let missing: Vec<Cow<str>> = sets.into_iter().flatten().collect::<FxHashSet<_>>().into_iter().collect();
        if missing.is_empty() {
            break;
        }
        // The missing words with their set bits, on the pool if there are at least PAR of them.
        let read = map((missing.len() >= PAR).then(self::pool).flatten(), &missing, |w| {
            let r = lang.word(w);
            let b = lang.bits(w, &r);
            let d = dot(lang, w, &r);
            (r, b, d)
        });
        let mut guard = cache.words.write().unwrap_or_else(PoisonError::into_inner);
        guard.reserve(missing.len());
        for (w, (e, bits, dot)) in missing.iter().zip(read) {
            guard.insert(w.as_ref().into(), Slot { reading: e, bits, dot });
        }
    }
    parts.into_iter().map(|x| x.unwrap()).collect()
}
