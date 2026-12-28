//! Stage 1, scan: text to tokens with keys.
//! - Word: a run of letters joined by inner apostrophes or hyphens (scan).
//! - Key: the string that is read and cached for a word (Token::key).

use crate::model::Language;
use crate::model::classes::{
    ACCENT, APOSTROPHE, CURRENCY, Classes, HYPHEN, MODIFIER, ORDINAL, RUN, STOP, UNIT, UNIT_JOIN,
};
use crate::stages::guess::features::Form;
use std::borrow::Cow;
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_script::UnicodeScript;

/// The longest token in characters. A longer word is not read, a longer run is cut into pieces (Runs::cuts).
pub(crate) const LONG: usize = 128;
/// The first character of the cache key of a word in capitals on a line in capitals (Token::key).
pub(crate) const CAPS: char = '\u{1}';
/// The first code of the edge marks in the key of a run: the text edge, then 1 + the index of each kind.
const MARK: u32 = 0xE000;
/// The first code of the joined marks: the left edge mark of a run that starts where the run before it ends, after a
/// letter. Its reading starts with the gap.
const JOINED: u32 = 0xE100;
/// The first code of the number marks (Runs::number_marks): after the right edge mark of a run key, per written number
/// the letter offsets of its start and end plus NUMBER. A run has at most LONG letters, so the codes stay in plane 15.
pub(crate) const NUMBER: u32 = 0xF0000;

/// char::is_alphanumeric, which walks a long table for a Hangul syllable.
fn alphanumeric(c: char) -> bool {
    matches!(c, '가'..='힣') || c.is_alphanumeric()
}

/// A character inside a word: alphanumeric, or a combining mark other than a variation selector.
pub(crate) fn is_letter(c: char) -> bool {
    alphanumeric(c) || !c.is_ascii() && is_combining_mark(c) && !matches!(c, '\u{fe00}'..='\u{fe0f}')
}

/// The zero-width characters: ZWSP, ZWNJ, ZWJ, WJ and the BOM.
pub(crate) fn zero_width(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}')
}

/// The soft hyphen, the zero-width characters and the bidi format characters. They join letters and are dropped from
/// keys.
pub(crate) fn joiner(c: char) -> bool {
    zero_width(c) || matches!(c, '\u{ad}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// w in form without joiners. The loader forms the words of the model file with it, so a key with a joiner matches the
/// word typed without it.
pub(crate) fn unjoined(form: Form, w: &str) -> String {
    form.apply(w).chars().filter(|&c| !joiner(c)).collect()
}

/// The start of the key of a word at byte start of s: with the dot before it after a letter (z.B.), else with an
/// apostrophe or accent right before it. A capitalised word glued on after a word of two or more letters (St.Gallen) is
/// no chain piece (glued). An apostrophe counts only where the language writes them.
fn key_start(s: &str, start: usize, apostrophe: bool, cl: &Classes) -> usize {
    let piece = |c: char| c.is_alphabetic() || is_letter(c) && !c.is_numeric();
    let mut before = s[..start].chars().rev();
    match before.next() {
        Some('.') if before.next().is_some_and(piece) && !(before.next().is_some_and(piece) && glued(&s[start..])) => {
            start - 1
        }
        Some(c) if apostrophe && cl.is(c, APOSTROPHE | ACCENT) => start - c.len_utf8(),
        _ => start,
    }
}

/// Whether x starts with a capitalised word that is no chain piece: two or more letters without a dot after them
/// (Müller), or more than four letters.
fn glued(x: &str) -> bool {
    let word = x.trim_start_matches(|c: char| c.is_alphabetic() || is_combining_mark(c));
    let mut letters = x[..x.len() - word.len()].chars().filter(|&c| c.is_alphabetic());
    x.starts_with(char::is_uppercase)
        && letters.nth(1).is_some()
        && (!word.starts_with('.') || letters.nth(2).is_some())
}

/// The start of the key of a unit symbol at byte start of s: with the mark right before it, else start.
fn unit_start(s: &str, start: usize, cl: &Classes) -> usize {
    let before = &s[..start];
    let lower = s[start..].chars().next().is_some_and(char::is_lowercase);
    match before.chars().next_back() {
        // °C
        Some(c) if cl.is(c, UNIT) => start - c.len_utf8(),
        // An ordinal indicator after a number: 1.º, 2.ª
        Some('.')
            if before[..start - 1].chars().next_back().is_some_and(char::is_numeric)
                && s[start..].chars().next().is_some_and(|c| cl.is(c, ORDINAL)) =>
        {
            start - 1
        }
        // km/h, kW·h, but I/O
        Some(c) if cl.is(c, UNIT_JOIN) && lower && !slashes(s, start, cl) => start - c.len_utf8(),
        // 12 m, 250 ml, 4x100 m, also after a thin or narrow space, but not after a model or user name (CD4 T, A400 M)
        Some(c) if c.is_whitespace() && number(s, start, cl) => start - c.len_utf8(),
        _ => start,
    }
}

/// Whether the letter at byte start of s is one of three or more single letters joined by / (m/w/d), so no unit symbol.
/// At most two parts on each side are looked at.
fn slashes(s: &str, start: usize, cl: &Classes) -> bool {
    let mut after = s[start..].chars();
    after.next().is_some_and(char::is_alphabetic)
        && !after.clone().next().is_some_and(char::is_alphanumeric)
        && singles(s[..start].chars().rev(), cl) + singles(after, cl) >= 2
}

/// How many single letters, at most two, follow in c, each after a character of the role unit_join (m/w/d).
fn singles(c: impl Iterator<Item = char>, cl: &Classes) -> usize {
    let (mut c, mut n) = (c.peekable(), 0);
    while n < 2
        && c.next().is_some_and(|x| cl.is(x, UNIT_JOIN))
        && c.next().is_some_and(char::is_alphabetic)
        && !c.peek().is_some_and(|x| x.is_alphanumeric())
    {
        n += 1;
    }
    n
}

/// The end of the key of a word that ends at byte end of s: with a dot after it and the letter after that dot, unless
/// that starts a glued word, else with an apostrophe or hyphen right after it.
fn key_end(s: &str, end: usize, apostrophe: bool, cl: &Classes) -> usize {
    match s[end..].strip_prefix('.') {
        Some(x) if glued(x) => end + 1,
        Some(x) => end + 1 + x.chars().next().filter(|c| c.is_alphabetic()).map_or(0, char::len_utf8),
        None => {
            let edge = |c: &char| apostrophe && cl.is(*c, APOSTROPHE | ACCENT) || cl.is(*c, HYPHEN);
            end + s[end..].chars().next().filter(edge).map_or(0, char::len_utf8)
        }
    }
}

/// The end of the HTML tag or comment that starts with the < at byte i of s, if one does. A tag is < or </, a name,
/// then >, /> or attributes with = up to > on the same line. Both end within 512 characters.
pub(crate) fn tag_end(s: &str, i: usize) -> Option<usize> {
    let tail = s[i..].strip_prefix("<")?;
    if tail.starts_with("!--") {
        let near = &s[i..s[i..].char_indices().nth(512).map_or(s.len(), |x| i + x.0)];
        return near.find("-->").map(|n| i + n + 3);
    }
    let name = tail.strip_prefix('/').unwrap_or(tail);
    let n = name.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(name.len());
    if n > 10 || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let near = &name[n..name.char_indices().nth(512).map_or(name.len(), |x| x.0)];
    let e = near.find(['>', '<', '\n']).filter(|&e| near[e..].starts_with('>'))?;
    let (inner, spaced) = (&near[..e], near.starts_with(char::is_whitespace));
    let tag = matches!(inner, "" | "/") || spaced && (inner.contains('=') || inner.ends_with('/'));
    tag.then(|| s.len() - name.len() + n + e + 1)
}

/// The start of the HTML tag (tag_end) that ends at the end of s, if one does.
pub(crate) fn tag_start(s: &str) -> Option<usize> {
    let near = s.ends_with('>').then(|| s.char_indices().rev().nth(512).map_or(0, |x| x.0))?;
    let from = near + s[near..].rfind(if s.ends_with("-->") { "<!--" } else { "<" })?;
    (tag_end(s, from) == Some(s.len())).then_some(from)
}

/// The text of s from byte from to its next word, with the first character of that word, without HTML tags.
pub(crate) fn gap_after(s: &str, from: usize) -> Cow<'_, str> {
    let mut kept = String::new();
    let (mut a, mut i) = (from, from);
    while let Some(c) = s[i..].chars().next() {
        if c == '<'
            && let Some(e) = tag_end(s, i)
        {
            kept.push_str(&s[a..i]);
            (a, i) = (e, e);
            continue;
        }
        i += c.len_utf8();
        if c.is_alphanumeric() {
            break;
        }
    }
    if a == from { Cow::Borrowed(&s[from..i]) } else { Cow::Owned(kept + &s[a..i]) }
}

/// The end of the address, markdown image, character reference or HTML tag that starts at byte i of s, if one does.
/// letter: what an address cannot follow. own: what a web address ends before. run holds the last run of e-mail
/// characters and its address end, so each is scanned once.
fn address_end(
    s: &str,
    i: usize,
    letter: impl Fn(char) -> bool,
    own: impl Fn(char) -> bool,
    run: &mut (usize, Option<usize>),
) -> Option<usize> {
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
    // A character reference after & (&amp;, &Auml;, not AT&T;) or &# (&#39;, &#9;).
    if s[..i].ends_with('&') || s[..i].ends_with("&#") {
        let n = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
        let least = if s[..i].ends_with('#') { 1 } else { 2 };
        if (least..=8).contains(&n)
            && rest[n..].starts_with(';')
            && (s[..i].ends_with('#') || rest[..n].contains(|c: char| c.is_ascii_lowercase()))
        {
            return Some(i + n + 1);
        }
    }
    let before = s[..i].trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '/' | '[' | '-' | '!'));
    if before.ends_with('<')
        && let Some(e) = tag_end(s, before.len() - 1).filter(|&e| e > i)
    {
        return Some(e);
    }
    // An address starts after a character that is not a letter.
    if s[..i].chars().next_back().is_some_and(letter) {
        return None;
    }
    let stop = |c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '»' | '”') || own(c);
    let starts = |p: &str| rest.as_bytes().get(..p.len()).is_some_and(|b| b.eq_ignore_ascii_case(p.as_bytes()));
    // A web address runs from http://, https:// or www. up to whitespace or a closing bracket or quote.
    if starts("http://") || starts("https://") || starts("www.") {
        return Some(i + rest.find(stop).unwrap_or(rest.len()));
    }
    // An e-mail address: letters, digits and . _ % + - with one @, and a dot in the part after it.
    if run.0 <= i {
        let part = |c: char| alphanumeric(c) || matches!(c, '.' | '_' | '%' | '+' | '-');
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

/// address_end in a script without spaces, whose letters are own: an address may touch them (请看https://x.org网站).
pub(crate) fn own_address(
    s: &str,
    i: usize,
    own: impl Fn(char) -> bool,
    run: &mut (usize, Option<usize>),
) -> Option<usize> {
    let e = address_end(s, i, |c| is_letter(c) && !own(c), &own, run)?;
    Some(if s[..e].ends_with('>') { e } else { i + s[i..e].find(own).unwrap_or(e - i) })
}

/// The addresses, markdown images, character references and tags of s (own_address), start and end, in order.
pub(crate) fn addresses(s: &str, own: impl Fn(char) -> bool) -> Vec<(usize, usize)> {
    let (mut out, mut memo, mut end, mut inside) = (vec![], (0, None), 0, false);
    for (i, c) in s.char_indices() {
        if i >= end
            && c.is_alphanumeric()
            && !inside
            && let Some(e) = own_address(s, i, &own, &mut memo).filter(|&e| e > i)
        {
            out.push((i, e));
            end = e;
        }
        inside = c.is_ascii_alphanumeric();
    }
    out
}

/// One word of a text: byte offsets start..end.
#[derive(Clone, Copy)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    /// The byte range of the key (see Token::key).
    pub(crate) key_start: usize,
    pub(crate) key_end: usize,
    /// Whether the word is in capitals on a line in capitals, and whether it is on such a line (see mark_capitals).
    caps: bool,
    line: bool,
    /// For a run of a run model, the edge marks of its key (Scan::edge).
    pub(crate) edge: Option<[char; 2]>,
}

/// The first character beside a run that has a width, None at the text edge or a line break.
fn beside(cs: impl Iterator<Item = char>) -> Option<char> {
    let mut cs = cs.filter(|&c| !zero_width(c));
    let c = cs.next()?;
    if space(c) && cs.find(|&c| !space(c)).is_none_or(|c| line_breaks(c, false) > 0) { None } else { Some(c) }
}

/// The end of the letters of s from byte i on, those that letter holds, with an apostrophe between two of them (Don't).
pub(crate) fn letters_end(
    s: &str,
    i: usize,
    letter: impl Fn(char) -> bool,
    apostrophe: impl Fn(char) -> bool,
) -> usize {
    let mut j = i;
    loop {
        j = s.len() - s[j..].trim_start_matches(&letter).len();
        let mut rest = s[j..].chars();
        match (rest.next(), rest.next()) {
            (Some(a), Some(b)) if j > i && apostrophe(a) && letter(b) && b.is_alphabetic() => j += a.len_utf8(),
            _ => return j,
        }
    }
}

/// The runs of a run model in s: stretches of letters (Scan::cluster), a long one cut into pieces (Runs::cuts), and the
/// foreign words between them (2024, iPhone, Wi-Fi) of at most LONG characters. The key of a token is its text between
/// two edge marks (Scan::edge), without zero-width characters. Runs::read_with reads both. All other text stays as
/// written.
fn scan_runs(s: &str, runs: &crate::model::runs::Runs) -> Vec<Token> {
    let u = &runs.scan;
    let before = |i: usize| beside(s[..i].chars().rev());
    let after = |i: usize| beside(s[i..].chars());
    let mut out: Vec<Token> = vec![];
    let mut i = 0;
    // The letters of the run from i: byte offset and letter.
    let mut letters: Vec<(usize, char)> = vec![];
    let mut memo = (0, None);
    while let Some(c) = s[i..].chars().next() {
        letters.clear();
        let mut j = i;
        loop {
            if let Some((n, x)) = u.cluster(&s[j..]) {
                letters.push((j, x));
                j += n;
                continue;
            }
            if letters.is_empty() {
                break;
            }
            let k = s.len() - s[j..].trim_start_matches(zero_width).len();
            if k == j || u.cluster(&s[k..]).is_none() {
                break;
            }
            j = k;
        }
        let joined = out.last().is_some_and(|t| t.end == i) && s[..i].chars().next_back().is_some_and(is_letter);
        if letters.is_empty() {
            // A tag or a comment (<!-- 我们 -->) stays.
            if let Some(e) = tag_end(s, i) {
                i = e;
                continue;
            }
            let mut j = i;
            if c.is_ascii_alphanumeric()
                && let Some(e) = own_address(s, i, |c| u.is_letter(c), &mut memo)
            {
                // An address is a foreign word that no model reads. Tags and references have no gap around them.
                if s[..e].ends_with(['>', ';']) {
                    i = e;
                    continue;
                }
                j = e;
            } else if c.is_alphanumeric() && !is_combining_mark(c) {
                let other = |x: char| is_letter(x) && !u.is_letter(x);
                j = letters_end(s, i, other, |x| u.classes.is(x, APOSTROPHE));
                // A hyphen joins two words of one foreign model (Wi-Fi).
                let mut models: Vec<_> = runs.foreign.iter().filter(|x| x.holds(&s[i..j])).collect();
                while s[j..].starts_with('-') {
                    let end = letters_end(s, j + 1, other, |x| u.classes.is(x, APOSTROPHE));
                    models.retain(|x| x.holds(&s[j..end]));
                    if end == j + 1 || models.is_empty() {
                        break;
                    }
                    j = end;
                }
            }
            if (1..=LONG).contains(&s[i..j].chars().count()) {
                out.push(Token {
                    edge: Some([u.edge(before(i), joined), u.edge(after(j), false)]),
                    ..Token::word(i, j, i, j)
                });
            }
            i = j.max(i + c.len_utf8());
            continue;
        }
        let n = letters.len();
        let cuts = if n > LONG { runs.cuts(&letters.iter().map(|x| x.1).collect::<Vec<char>>()) } else { vec![0, n] };
        for w in cuts.windows(2) {
            let (a, b) = (letters[w[0]].0, letters.get(w[1]).map_or(j, |x| x.0));
            // A cut is the text edge for the decisions.
            let l = if w[0] == 0 { u.edge(before(i), joined) } else { u.edge(None, is_letter(letters[w[0] - 1].1)) };
            let r = u.edge(if w[1] == n { after(j) } else { None }, false);
            out.push(Token { edge: Some([l, r]), ..Token::word(a, b, a, b) });
        }
        i = j;
    }
    out
}

/// A set of characters, a bit each by code point.
#[derive(Default)]
pub(crate) struct Letters(Vec<u64>);

impl Letters {
    pub(crate) fn insert(&mut self, c: char) {
        let i = c as usize;
        if self.0.len() <= i / 64 {
            self.0.resize(i / 64 + 1, 0);
        }
        self.0[i / 64] |= 1 << (i % 64);
    }

    pub(crate) fn contains(&self, c: char) -> bool {
        let i = c as usize;
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }
}

/// The runs of a model and the kinds of the characters beyond them (scan_runs).
pub struct Scan {
    letters: Letters,
    /// The character classes of the model, with the edge and script kinds.
    pub classes: Arc<Classes>,
}

impl Scan {
    /// The scanner of the letters of the model that have the role run. A zero-width character is no letter.
    pub(crate) fn new(classes: Arc<Classes>, mut letters: Letters) -> Scan {
        for (i, w) in letters.0.iter_mut().enumerate().filter(|x| *x.1 != 0) {
            let run = |b: &u32| char::from_u32(i as u32 * 64 + b).is_some_and(|c| classes.is(c, RUN) && !zero_width(c));
            *w &= (0..64).filter(run).fold(0, |x, b| x | 1 << b);
        }
        Scan { letters, classes }
    }

    pub(crate) fn is_letter(&self, c: char) -> bool {
        self.letters.contains(c)
    }

    /// The first character of rest and its byte length, if it is a letter. The text is in NFC.
    pub fn cluster(&self, rest: &str) -> Option<(usize, char)> {
        let c = rest.chars().next()?;
        self.is_letter(c).then_some((c.len_utf8(), c))
    }

    /// The edge kind in the key mark c: 0 at the text edge, a line break or a cut, else 1 + its index in the kinds.
    pub(crate) fn kind(&self, c: char) -> Option<usize> {
        let k = c as u32;
        let base = if k >= JOINED { JOINED } else { MARK };
        k.checked_sub(base).map(|k| k as usize).filter(|&k| k <= self.classes.edge_names.len())
    }

    /// Whether the key mark c is joined (Scan::edge): the reading of the run after it starts with the gap.
    pub(crate) fn joined(&self, c: char) -> bool {
        c as u32 >= JOINED
    }

    /// The name of the edge kind k, of a run's edge before it (left) or after it.
    pub fn name(&self, k: usize, left: bool) -> &str {
        match k {
            0 if left => "START",
            0 => "END",
            k => &self.classes.edge_names[k - 1],
        }
    }

    /// The key mark of the edge beyond a run, from the character next to it, joined or not (JOINED). None and a line
    /// break are the text edge: a line reads as it does alone.
    pub fn edge(&self, c: Option<char>, joined: bool) -> char {
        let kind = c.filter(|&c| line_breaks(c, false) == 0).map_or(0, |c| 1 + self.classes.of(c).edge as u32);
        // There are at most 254 kinds (classes.rs edge_table), so the code is a private-use character before JOINED.
        char::from_u32(if joined { JOINED } else { MARK } + kind).expect("U+E000 to U+E1FE are characters")
    }

    /// A run key as its two edge marks, the run and the number marks after them (NUMBER).
    pub(crate) fn parse_key<'a>(&self, key: &'a str) -> (char, &'a str, char, &'a str) {
        let head = key.trim_end_matches(|c| c as u32 >= NUMBER);
        let mut it = head.chars();
        match (it.next(), it.next_back()) {
            (Some(a), Some(b)) if self.kind(a).is_some() && self.kind(b).is_some() && !it.as_str().is_empty() => {
                (a, it.as_str(), b, &key[head.len()..])
            }
            _ => unreachable!("a run key has its two edge marks"),
        }
    }
}

impl Token {
    /// A word of bytes start..end, its key at bytes key_start..key_end, not on a line in capitals and no run.
    fn word(start: usize, end: usize, key_start: usize, key_end: usize) -> Token {
        Token { start, end, key_start, key_end, caps: false, line: false, edge: None }
    }

    /// The string that is read and cached for this token (Key): the word with the marks around it that change its
    /// reading.
    /// - CAPS first, for a word in capitals on a line in capitals.
    /// - Before the word (key_start, unit_start) a dot (.Ing. of Dipl.Ing.), an apostrophe ('n'), or for a unit symbol
    ///   the whitespace, /, ° or ordinal dot (" m" of 12 m, "/h", °C).
    /// - After it (key_end) a dot and the letter after it (Dipl.I), a dot (usw.), or an apostrophe, accent or hyphen
    ///   (F-).
    pub(crate) fn key<'a>(&self, s: &'a str) -> Cow<'a, str> {
        let k = &s[self.key_start..self.key_end];
        if let Some([a, b]) = self.edge {
            // A run without its zero-width characters (scan_runs).
            let mut key = String::with_capacity(k.len() + 6);
            key.push(a);
            key.extend(k.chars().filter(|&c| !zero_width(c)));
            key.push(b);
            return Cow::Owned(key);
        }
        if self.caps { Cow::Owned(format!("{CAPS}{k}")) } else { Cow::Borrowed(k) }
    }
}

/// A cache key of Token::key split into its parts. The readers of a key read these, not the key.
pub(crate) struct Key<'a> {
    /// Whether the key starts with CAPS.
    pub caps: bool,
    /// The key without CAPS: lead, word and dotted.
    pub text: &'a str,
    /// The mark before the word, empty for none (Token::key).
    pub lead: &'a str,
    /// The word up to its first dot, with an apostrophe, accent or hyphen after it (dogs', F-).
    pub word: &'a str,
    /// The rest from that dot: empty, a dot (usw.), or a dot and more (Dipl.I, z.B., z. B.).
    pub dotted: &'a str,
}

impl<'a> Key<'a> {
    pub(crate) fn new(key: &'a str, cl: &Classes) -> Key<'a> {
        let text = key.strip_prefix(CAPS).unwrap_or(key);
        let mark =
            |c: &char| *c == '.' || c.is_whitespace() || cl.is(*c, APOSTROPHE | ACCENT | HYPHEN | UNIT | UNIT_JOIN);
        let (lead, rest) = text.split_at(text.chars().next().filter(mark).map_or(0, char::len_utf8));
        let (word, dotted) = rest.split_at(rest.find('.').unwrap_or(rest.len()));
        Key { caps: text.len() < key.len(), text, lead, word, dotted }
    }
}

/// Whether the word w has two or more letters, all capitals.
fn capitals(w: &str) -> bool {
    w.chars().all(|c| c.is_uppercase() || !c.is_alphabetic()) && w.chars().filter(|c| c.is_uppercase()).nth(1).is_some()
}

/// Mark the words in capitals of each line of s on which at least half of the letters and at least two words are in
/// capitals. Written numbers do not count.
fn mark_capitals(s: &str, lang: &Language, nums: &[(usize, usize)], tokens: &mut [Token]) {
    let (mut i, mut a) = (0, 0);
    // nums are in order and do not overlap
    let in_num = |k: usize| nums.get(nums.partition_point(|x| x.1 <= k)).is_some_and(|x| x.0 <= k);
    for line in s.split_inclusive(|c| line_breaks(c, false) > 0) {
        let b = a + line.len();
        let j = i + tokens[i..].iter().take_while(|t| t.start < b).count();
        let words = || tokens[i..j].iter().map(|t| &s[t.start..t.end]);
        let caps = words().filter(|w| capitals(w)).count();
        if caps >= 2 {
            let (letters, upper) = line
                .char_indices()
                .filter(|&(k, c)| c.is_alphabetic() && !in_num(a + k))
                .map(|x| x.1)
                .fold((0, 0), |(n, u), c| (n + 1, u + usize::from(c.is_uppercase())));
            if 2 * upper >= letters {
                // Among words in lower case, short words in capitals that no list holds are abbreviations (La RATP et
                // la SNCF).
                let small = |t: &&Token| s[t.start..].starts_with(char::is_lowercase) && !in_num(t.start);
                let short = 2 * tokens[i..j].iter().filter(small).count() >= caps
                    && words().filter(|w| capitals(w)).all(|w| w.chars().count() <= 5);
                for t in &mut tokens[i..j] {
                    let w = &s[t.start..t.end];
                    (t.caps, t.line) = (capitals(w) && !lang.foreign_holds(w) && !(short && !lang.listed(w)), true);
                }
            }
        }
        (i, a) = (j, b);
    }
}

/// Whether s ends in a run of two or more alphabetic letters.
fn two_letters_before(s: &str) -> bool {
    s.chars().rev().take_while(|c| c.is_alphabetic()).nth(1).is_some()
}

/// Whether the characters cs are one capital letter (A, É).
pub(crate) fn single_capital(mut cs: impl Iterator<Item = char>) -> bool {
    cs.next().is_some_and(char::is_uppercase) && cs.next().is_none()
}

/// The parts of a camel case word, cut before each capital between two lower-case letters (OlafScholz, not BioNTech),
/// if each has three or more letters.
fn camel_cuts(run: &str) -> Option<Vec<(usize, usize)>> {
    let cs: Vec<(usize, char)> = run.char_indices().collect();
    let mut cuts: Vec<usize> = (1..cs.len())
        .filter(|&k| {
            cs[k - 1].1.is_lowercase() && cs[k].1.is_uppercase() && cs.get(k + 1).is_some_and(|c| c.1.is_lowercase())
        })
        .collect();
    cuts.insert(0, 0);
    cuts.push(cs.len());
    let at = |k: usize| cs.get(k).map_or(run.len(), |x| x.0);
    let parts: Vec<(usize, usize)> = cuts.windows(2).map(|w| (w[0], w[1])).collect();
    (parts.len() > 1 && cs.iter().all(|c| c.1.is_alphabetic()) && parts.iter().all(|(a, b)| b - a >= 3))
        .then(|| parts.iter().map(|&(a, b)| (at(a), at(b))).collect())
}

/// Scan s for words and return their tokens in order. A word starts at an alphanumeric character. nums are the written
/// numbers of s.
pub(crate) fn scan(s: &str, lang: &Language, nums: &[(usize, usize)]) -> Vec<Token> {
    if let Some(u) = &lang.runs {
        return scan_runs(s, u);
    }
    let cl = &*lang.classes;
    // A letter of another script that is no letter of the alphabet. Apostrophes and modifier letters (ʻ) are not
    // foreign.
    let foreign = |c: char| {
        !lang.crf.index.contains_key(&c)
            && !lang.scripts.contains(&c.script())
            && c.is_alphabetic()
            && !is_combining_mark(c)
            && !cl.is(c, APOSTROPHE | MODIFIER)
    };
    let (ending_marks, apostrophe) = (&lang.ending_marks, lang.crf.spelling.apostrophe);
    let mut out = vec![];
    let mut it = s.char_indices().peekable();
    let mut memo = (0, None);
    while let Some((i, c)) = it.next() {
        if !alphanumeric(c) {
            continue;
        }
        if let Some(e) = address_end(s, i, is_letter, |_| false, &mut memo) {
            while it.peek().is_some_and(|&(j, _)| j < e) {
                it.next();
            }
            continue;
        }
        let start = i;
        let (mut end, mut unread) = (i + c.len_utf8(), c.is_numeric() || foreign(c));
        let (mut piece, mut joined) = (start, false);
        loop {
            while let Some(&(j, d)) = it.peek() {
                if !is_letter(d) {
                    break;
                }
                unread |= d.is_numeric() || foreign(d);
                it.next();
                end = j + d.len_utf8();
            }
            // joined_marks join two words of the alphabet that have a vowel letter (‘것’이라고), once in a word.
            let own = |c: char| c.is_alphabetic() && !foreign(c);
            let next = s[end..].trim_start_matches(|c| lang.joined_marks.contains(&c));
            let past = s.len() - next.len();
            if past > end
                && !joined
                && next.starts_with(own)
                && s[..end].ends_with(own)
                && [&s[start..end], first_word(next)].into_iter().all(|w| lang.has_vowel_letter(w))
            {
                while it.next_if(|x| x.0 < past).is_some() {}
                joined = true;
                continue;
            }
            let clitic = |j: usize| (1..=2).contains(&first_word(&s[j..]).chars().count());
            // An apostrophe (where the language writes them), hyphen or joiner joins two runs. An accent does so only
            // beside a run of one or two letters (l´air, don´t), because it also stands between two words by mistake. A
            // mark of joined_endings joins where Language::joined says so (eine:n).
            // An apostrophe between two letters of a foreign model joins them (Children's in Korean text).
            let inner = |j: usize, d: char| {
                let (before, after) = (s[..j].chars().next_back(), s[j + d.len_utf8()..].chars().next());
                cl.is(d, APOSTROPHE)
                    && before
                        .zip(after)
                        .is_some_and(|(a, b)| lang.foreign_holds(&s[j - a.len_utf8()..j + d.len_utf8() + b.len_utf8()]))
            };
            match it.peek() {
                Some(&(j, d))
                    if apostrophe
                        && (cl.is(d, APOSTROPHE)
                            || cl.is(d, ACCENT)
                                && (clitic(j + d.len_utf8()) || s[piece..j].chars().nth(2).is_none()))
                        || cl.is(d, HYPHEN)
                        || joiner(d)
                        || inner(j, d)
                        || lang.joined(s, j) =>
                {
                    match s[j + d.len_utf8()..].chars().next() {
                        Some(e) if e.is_alphanumeric() => {
                            it.next();
                            end = j + d.len_utf8();
                            piece = end;
                        }
                        _ => break,
                    }
                }
                _ => break,
            }
        }
        if s[start..end].chars().nth(LONG).is_some() {
            continue;
        }
        let single = s[start..end].chars().nth(1).is_none();
        if single && s[start..end].chars().all(char::is_uppercase) && s[end..].starts_with(|c| cl.is(c, CURRENCY)) {
            continue;
        }
        // Of a word with a numeral or a foreign letter only the hyphen parts without one are kept, with the hyphen in
        // the key (26-Jährige gives -Jährige). A part is also cut where a numeral or foreign letter meets a letter
        // without case (2022년 gives 년, LG전자 gives 전자). A cased one is part of a code or an ending (CO2, 20th). A part
        // that a foreign model holds is a word too (idea는).
        if unread {
            // The run from a: whether it holds a numeral or foreign letter (None while empty), and whether a hyphen is
            // right before it. The end of the word counts as a hyphen.
            let (mut a, mut held, mut hyphen, mut prev) = (start, None, false, '-');
            for (j, d) in s[start..end].char_indices().map(|(j, d)| (start + j, d)).chain([(end, '-')]) {
                let is_hyphen = |d: char| j == end || cl.is(d, HYPHEN);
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
                        key_start(s, a, apostrophe, cl)
                    } else {
                        a
                    };
                    let ke = if !is_hyphen(d) {
                        j
                    } else if j < end {
                        j + d.len_utf8()
                    } else {
                        key_end(s, j, apostrophe, cl)
                    };
                    out.push(Token::word(a, j, ks, ke));
                } else if a < j && lang.foreign_holds(&s[a..j]) {
                    out.push(Token::word(a, j, a, j));
                }
                (a, held, hyphen) =
                    if is_hyphen(d) { (j + d.len_utf8(), None, true) } else { (j, Some(unread), false) };
            }
            continue;
        }
        // One letter takes a unit mark after it, or a dot and an ordinal sign, if the exception list holds both (N°,
        // n.º).
        let rest = &s[end..];
        let mut after = rest.chars();
        let mark = match (after.next(), after.next()) {
            (Some(c), _) if cl.is(c, UNIT) => Some(&rest[..c.len_utf8()]),
            (Some('.'), Some(c)) if cl.is(c, ORDINAL) => Some(&rest[..1 + c.len_utf8()]),
            _ => None,
        };
        let mark = mark
            .filter(|m| !s[end + m.len()..].starts_with(char::is_alphabetic))
            .filter(|m| lang.chain_entry(&lang.straight(&format!("{}{m}", &s[start..end])), false).is_some());
        if single && let Some(m) = mark {
            for _ in m.chars() {
                it.next();
            }
            end += m.len();
        }
        // A run after a mark of ending_marks is an ending, not a word, in lower case or all in capitals
        // (lecteur·rice·s).
        let ending_mark = s[..start].chars().next_back().filter(|c| ending_marks.contains(c));
        let prev = ending_mark.and_then(|m| s[..start - m.len_utf8()].chars().next_back());
        let word = &s[start..end];
        let ending = !word.chars().any(char::is_uppercase)
            || prev.is_some_and(char::is_uppercase) && word.chars().all(|c| !c.is_lowercase());
        if prev.is_some_and(is_letter) && ending {
            continue;
        }
        // So are one to three lower-case letters in brackets after two letters or such brackets (étudiant(e)s, not
        // f(x)).
        let short = |w: &str| w.chars().nth(3).is_none() && w.chars().all(char::is_lowercase);
        let open = |i: usize| s[..i].strip_suffix('(').is_some_and(two_letters_before);
        let after = s[..start].strip_suffix(')').is_some_and(|b| {
            let inner = &b[b.trim_end_matches(is_letter).len()..];
            !inner.is_empty() && short(inner) && open(b.len() - inner.len())
        });
        if short(word) && (open(start) && s[end..].starts_with(')') || after) {
            continue;
        }
        // A word after # or @ in camel case is read as its parts (camel_cuts), unless the exception list holds it.
        if matches!(s[..start].chars().next_back(), Some('#' | '@'))
            && lang.entry(word).is_none()
            && let Some(cuts) = camel_cuts(word)
        {
            for (a, b) in cuts {
                out.push(Token::word(start + a, start + b, start + a, start + b));
            }
            continue;
        }
        // A unit symbol of one letter takes the mark before it into its key. In NFD a Hangul syllable (3 개) is two or
        // three letters and stays a word.
        let sp = &lang.crf.spelling;
        let ks = match key_start(s, start, apostrophe, cl) {
            k if k == start
                && match sp.form {
                    Form::Nfc => word.chars().nth(1).is_none(),
                    Form::Nfd => word.nfd().nth(1).is_none(),
                } =>
            {
                unit_start(s, start, cl)
            }
            k => k,
        };
        out.push(Token::word(start, end, ks, key_end(s, end, apostrophe, cl)));
    }
    mark_capitals(s, lang, nums, &mut out);
    // A word that Language::spelled_caps would spell reads as on a line in capitals next to another word in capitals
    // (CAPO DI LEUCA, but l'AI). A long text may be cut at a blank line, so the rule never looks across one.
    for i in 0..out.len() {
        let t = out[i];
        if t.caps || t.end - t.start > 4 || !lang.spelled_caps(&s[t.start..t.end]) {
            continue;
        }
        // Whether the word other, with the gap between the two, is such a neighbour.
        let next_to = |other: &Token, gap: &str| {
            capitals(&s[other.start..other.end]) && gap.chars().all(char::is_whitespace) && breaks(gap) < 2
        };
        if i > 0 && next_to(&out[i - 1], &s[out[i - 1].end..t.start])
            || out.get(i + 1).is_some_and(|n| next_to(n, &s[t.end..n.start]))
        {
            out[i].caps = true;
        }
    }
    chains(s, out, lang)
}

/// Merge the longest chain of 2 to 4 dotted pieces that the exception list holds as one key (z.B., z. B., J.-C.) into
/// one token. A piece has at most 4 letters. The last one of a chain without a gap may have no dot (dott.ssa).
fn chains(s: &str, tokens: Vec<Token>, lang: &Language) -> Vec<Token> {
    let dotted = |t: &Token| s[t.end..].starts_with('.');
    let short = |t: &Token| {
        let w = &s[t.start..t.end];
        w.chars().nth(4).is_none() && w.chars().all(char::is_alphabetic)
    };
    let piece = |t: &Token| short(t) && dotted(t);
    let touch = |a: usize, b: usize| {
        b < tokens.len() && piece(&tokens[a]) && piece(&tokens[b]) && tokens[b].start == tokens[a].end + 1
    };
    let (mut out, mut i) = (Vec::with_capacity(tokens.len()), 0);
    while i < tokens.len() {
        // held: the last piece of the longest chain held, and the end of its token.
        let (mut key, mut held, mut j) = (String::new(), None, i);
        while j < tokens.len() && j - i < 4 && dotted(&tokens[i.max(j.saturating_sub(1))]) && short(&tokens[j]) {
            let t = &tokens[j];
            let gap = if j > i { &s[tokens[j - 1].end + 1..t.start] } else { "" };
            // Pieces are joined by nothing, a hyphen or one whitespace character that is no line break.
            let mut g = gap.chars();
            let (c, one) = (g.next(), g.next().is_none());
            let hyphen = one && c.is_some_and(|c| lang.classes.is(c, HYPHEN));
            if !(gap.is_empty() || hyphen || one && c.is_some_and(space)) {
                break;
            }
            if hyphen {
                key.push('-');
            }
            key.push_str(&s[t.start..t.end]);
            // The key is the chain without its spaces in the model's form (Language::straight).
            let entry = |key: &str| j > i && lang.chain_entry(&lang.straight(key), tokens[i].line).is_some();
            if dotted(t) && entry(&format!("{key}.")) {
                held = Some((j, t.end + 1));
            } else if gap.is_empty()
                && !s[t.end..].strip_prefix('.').is_some_and(|r| r.starts_with(char::is_alphabetic))
                && entry(&key)
            {
                held = Some((j, t.end));
            }
            key.push('.');
            j += 1;
        }
        // Single capitals that no other piece touches (F.B.I.) are merged too. Other chains not held stay apart
        // (a.a.O.).
        let capital = |t: &Token| single_capital(s[t.start..t.end].chars());
        let mut k = i;
        while k - i < LONG && k + 1 < tokens.len() && capital(&tokens[k]) && capital(&tokens[k + 1]) && touch(k, k + 1)
        {
            k += 1;
        }
        let capitals = (k > i && capital(&tokens[i]) && !(i > 0 && touch(i - 1, i)) && !touch(k, k + 1))
            .then(|| (k, tokens[k].end + 1));
        // A chain that a piece touches without a gap, before or after, is part of a longer one (S.A. in U.S.A.).
        match held.filter(|&(j, _)| !(i > 0 && touch(i - 1, i)) && !touch(j, j + 1)).or(capitals) {
            Some((j, end)) => {
                let a = tokens[i];
                let chain = Token::word(a.start, tokens[j].end, a.start, end);
                out.push(Token { caps: a.line, line: a.line, ..chain });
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

/// The line breaks c adds, given whether the character before was \r (cr). \r\n counts once, a paragraph separator
/// twice.
pub(crate) fn line_breaks(c: char, cr: bool) -> usize {
    match c {
        '\n' if cr => 0,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' => 1,
        '\u{2029}' => 2,
        _ => 0,
    }
}

/// Whether c is whitespace that breaks no line.
pub(crate) fn space(c: char) -> bool {
    c.is_whitespace() && line_breaks(c, false) == 0
}

/// The word s starts with.
pub(crate) fn first_word(s: &str) -> &str {
    &s[..s.find(|c| !is_letter(c)).unwrap_or(s.len())]
}

/// Whether a long text may be cut at the line break at byte i of s: the break ends a blank line, or follows a stop and
/// the next character is a letter that is not lower case. The word after it starts a sentence (Walk::decide), so the
/// pieces read as the whole text. No cut in an HTML comment.
pub(crate) fn cut_at(s: &str, i: usize, cl: &Classes) -> bool {
    let before = s[..i].trim_end_matches(char::is_whitespace);
    let gap = breaks(&s[before.len()..=i]) >= 2
        || before.ends_with(|c| cl.is(c, STOP))
            && s[i..].trim_start().starts_with(|c: char| c.is_alphabetic() && !c.is_lowercase());
    gap && {
        let near = s[..i].char_indices().rev().nth(512).map_or(0, |x| x.0);
        !s[near..i].rfind("<!--").is_some_and(|k| tag_end(s, near + k).is_some_and(|e| e > i))
    }
}

pub(crate) fn breaks(gap: &str) -> usize {
    let (mut n, mut cr) = (0, false);
    for c in gap.chars() {
        n += line_breaks(c, cr);
        cr = c == '\r';
    }
    n
}

/// Whether a number stands right before byte start of s (10:30 am, 4x100 m, not MP3 am or U-46 s), with a number_gap
/// between.
pub(crate) fn number(s: &str, start: usize, cl: &Classes) -> bool {
    let hyphen = |c: char| cl.is(c, HYPHEN);
    let before = s[..start].trim_end_matches(|c: char| c.is_whitespace() || c == '.' || joiner(c));
    let (gap, run) = (
        &s[before.len()..start],
        before[before.trim_end_matches(|c: char| c.is_alphanumeric() || hyphen(c)).len()..].trim_start_matches(hyphen),
    );
    // After any leading hyphen, the run starts and ends with a digit.
    number_gap(gap) && run.ends_with(char::is_numeric) && run.starts_with(char::is_numeric)
}

/// Whether gap may stand between a number and the word after it: whitespace, joiners or dots, not empty, without a
/// blank line or the end of a sentence (Fin 2023. Est).
pub(crate) fn number_gap(gap: &str) -> bool {
    !gap.is_empty()
        && gap.chars().all(|c| c.is_whitespace() || c == '.' || joiner(c))
        && breaks(gap) < 2
        && !gap.split_once('.').is_some_and(|(_, x)| x.contains(char::is_whitespace))
}

impl Language {
    /// key at its first joined_marks: the letters before them, the marks and the letters after them.
    pub(crate) fn at_mark<'k>(&self, key: &'k str) -> Option<(&'k str, &'k str, &'k str)> {
        let mark = |c| self.joined_marks.contains(&c);
        let (before, rest) = key.split_at(key.find(mark)?);
        let after = rest.trim_start_matches(mark);
        Some((before, &rest[..rest.len() - after.len()], after))
    }

    /// w in the model's normalization form without joiners, with every apostrophe and accent as ' and every hyphen as
    /// -.
    pub(crate) fn straight(&self, w: &str) -> String {
        let w = self.crf.spelling.form.apply(w);
        // The marks become ' and -, which are no longer, so the string is sized once.
        let mut out = String::with_capacity(w.len());
        out.extend(w.chars().filter(|&c| !joiner(c)).map(|c| match self.classes.of(c).roles {
            r if r & (APOSTROPHE | ACCENT) != 0 => '\'',
            r if r & HYPHEN != 0 => '-',
            _ => c,
        }));
        out
    }

    /// Whether one of joined_endings starts at byte j of s after a stem of two or more letters (Kolleg*innen, not m:n).
    /// Lower-case letters may follow only after one of joined_middles (Täter*innenschutz).
    pub fn joined(&self, s: &str, j: usize) -> bool {
        self.joined_endings.iter().any(|e| {
            s[j..].strip_prefix(e.as_str()).is_some_and(|r| {
                !r.starts_with(is_letter) || r.starts_with(char::is_lowercase) && self.joined_middles.contains(e)
            })
        }) && two_letters_before(&s[..j])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_end_and_start() {
        for tag in ["<i>", "</B>", "<h1>", "<br/>", "<br />", "<a href=\"x.html\">", "<p\tid=é>", "<!-- a > b\nc -->"]
        {
            let s = format!("é{tag}");
            assert_eq!((tag_end(&s, 2), tag_start(&s)), (Some(s.len()), Some(2)), "{tag}");
        }
        let long = format!("<a b=\"{}\">", "é".repeat(600));
        for text in
            ["<", "<>", "< b>", "<3>", "<b", "<b c>", "<a b=1\n>", "<a b=1 <i>", "<!-- a", "<abcdefghijk>", &long]
        {
            assert_eq!(tag_end(text, 0), None, "{text}");
        }
        assert_eq!((tag_start("a > b >"), tag_start("a b"), tag_start("")), (None, None, None));
    }

    #[test]
    fn gaps_leave_out_tags() {
        for (s, gap) in [
            (", </b> <i>next", ",  n"),
            (" next", " n"),
            (" <3 x", " <3"),
            ("<br><br>", ""),
            ("", ""),
            (". <!-- no -->Next", ". N"),
        ] {
            assert_eq!(gap_after(s, 0), gap, "{s}");
        }
    }
}
