//! Heteronyms: words with one spelling and several readings that depend on the sentence (a record, to record). The
//! features of the words around such a word score its readings (Heteronyms::choose).

use crate::dist::softmax;
use crate::model::classes::{APOSTROPHE, Classes};
use crate::model::load::{PHONES, Part, Parts, packed, refuse};
use crate::packed::Packed;
use crate::stages::scan::{Key, cut_at, is_letter, tag_end, tag_start};
use crate::stages::weighted::{Atom, Header, Place, Template, Weighted};
use rustc_hash::FxHashMap;
use serde::Deserialize;

/// The heteronyms section of the model file: weighted features (weighted.rs) of the words around a heteronym. A word is
/// lower case, NUMBER, or one other character. The labels of a header are the readings of its word by number, - for
/// none. The first header has no word, its features are those that all heteronyms share.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HeteronymsFile {
    /// Each word with its readings, phones joined by spaces.
    words: FxHashMap<String, Vec<String>>,
    /// Class to its words, joined by spaces. An ending is written -ing. A word with no other class is its own class.
    classes: FxHashMap<String, String>,
    own: String,
    templates: Vec<Template<Value>>,
    /// The table of the headers and features.
    text: Part,
    /// The 8-bit weights.
    weights: Part,
}

/// A value of the word at an offset, EDGE beyond the text: the word (its ending if it has no class of its own), its
/// last three letters, its class.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Value {
    Word,
    Ending,
    Class,
}

/// A written number as a neighbour (HeteronymsFile).
const NUMBER: &str = "#";
/// The value of a name (a capital inside a sentence, for a word without a class) and of the edge of the text.
const NAME: &str = "NAME";
const EDGE: &str = "^";
/// The class of a word whose ending has none.
const OTHER: &str = "=?";
/// The characters after which a capital starts a sentence, a quote or a title, so it marks no name.
const OPENS: &str = ".!?:\"“”‘()[]*•-–—";

/// The marks that can enclose a word: quotes, brackets and markdown stars.
const WRAPS: &str = "\"“”„«»‘’()[]*_";
const BRACKETS: &str = "()[]";

/// The values of a word near a heteronym, by Value.
type Near = [String; 3];

/// The words before and after a heteronym, the nearest one first.
struct Around(Vec<Near>, Vec<Near>);

impl Place<Value> for Around {
    fn value(&self, (value, a, _): Atom<Value>, v: &mut String) -> bool {
        let near = if a < 0 { &self.0 } else { &self.1 }.get(a.unsigned_abs() as usize - 1);
        v.push_str(near.map_or(EDGE, |x| &x[value as usize]));
        true
    }

    fn side(&self, left: bool) -> usize {
        if left { self.0.len() } else { self.1.len() }
    }
}

/// The heteronyms of a language with the model that picks their readings (HeteronymsFile).
pub struct Heteronyms {
    /// The words and -endings with a class, and what it is.
    classes: FxHashMap<String, String>,
    /// The number of words read on each side.
    side: usize,
    /// The label of a header is the number of a reading.
    model: Weighted<Value, Option<usize>>,
    /// Per header the readings of its word.
    readings: Vec<Vec<Packed>>,
}

impl Heteronyms {
    pub(crate) fn new(f: HeteronymsFile, parts: Parts) -> Result<Heteronyms, String> {
        let bad = |why: &str| format!("model heteronyms: {why}");
        let label = |w: &str, x: &str| match x {
            "-" => Some(None),
            _ => x.parse().ok().filter(|&i| f.words.get(w).is_some_and(|list| i < list.len())).map(Some),
        };
        let mut weights = parts.bytes(f.weights, "heteronyms weights")?;
        let model = Weighted::new(f.templates, parts.table(f.text, "heteronyms", PHONES)?, &mut weights, label)?;
        let mut side = 0;
        for (a, n) in model.templates.iter().flat_map(|(_, atoms, n)| atoms.iter().map(|x| (x.1.unsigned_abs(), *n))) {
            refuse(a == 0, || bad("a template at offset 0"))?;
            side = side.max((a + n - 1) as usize);
        }
        let first = model.by_key.get("").filter(|heads| heads[..] == [0]).map(|_| &model.heads[0]);
        let first = first.ok_or_else(|| bad("a header"))?;
        let odd = |(i, h): (usize, &Header<_>)| {
            (h.labels.len(), h.scale) != (first.labels.len(), first.scale)
                || h.labels.iter().all(Option::is_none) != (i == 0)
        };
        refuse(model.heads.iter().enumerate().any(odd), || bad("a header"))?;
        refuse(!weights.is_empty(), || bad("weights left over"))?;
        let mut readings = vec![vec![]; model.heads.len()];
        for (w, list) in &f.words {
            let heads = model.by_key.get(&**w).ok_or_else(|| bad(&format!("no header of {w}")))?;
            readings[heads[0] as usize] = list.iter().map(|r| packed(r)).collect::<Result<_, _>>()?;
        }
        let own = f.own.split(' ').map(|w| (w.into(), w.into()));
        let classes = f.classes.iter().flat_map(|(c, ws)| ws.split(' ').map(move |w| (w.into(), c.clone())));
        Ok(Heteronyms { classes: classes.chain(own).collect(), side, model, readings })
    }

    /// The header of the word with cache key key, None if it is no heteronym. Quotes and hyphens at its ends do not
    /// count.
    pub(crate) fn find(&self, key: &str, cl: &Classes) -> Option<u32> {
        let k = Key::new(key, cl);
        if !k.lead.is_empty() && !k.lead.starts_with(|c| cl.is(c, APOSTROPHE)) || k.dotted.len() > 1 {
            return None;
        }
        let w = k.word.trim_end_matches(|c| !is_letter(c)).to_lowercase();
        self.model.by_key.get(&*w).filter(|_| !w.is_empty()).map(|heads| heads[0])
    }

    /// The readings of the heteronym of header head at bytes at of the text with their probabilities, the likeliest
    /// first. A reading scores as the best of its labels.
    pub(crate) fn choose(&self, head: u32, text: &Text, at: (usize, usize)) -> Vec<(&Packed, f64)> {
        let (start, end) = text.unwrapped(at);
        let heads = &self.model.heads;
        let own = &heads[head as usize];
        let around = Around(self.before(text, start), self.after(text, end));
        let score = self.model.score(&[&heads[0], own], &around);
        let readings = &self.readings[head as usize];
        let best = |k| own.labels.iter().zip(&score).filter(|x| *x.0 == Some(k)).map(|x| *x.1).fold(f64::MIN, f64::max);
        let p = softmax(&(0..readings.len()).map(best).collect::<Vec<_>>());
        let mut list: Vec<_> = readings.iter().zip(p).collect();
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        list
    }

    /// The words before byte at, the nearest one first.
    fn before(&self, text: &Text, mut at: usize) -> Vec<Near> {
        (0..self.side)
            .map_while(|_| {
                let end = text.back(at);
                let (last, c) = text.s[..end].char_indices().next_back().filter(|_| !text.edge(end, at))?;
                let k = text.nums.partition_point(|x| x.1 < end);
                let number = text.nums.get(k).filter(|x| x.0 < end);
                at = match number {
                    Some(x) => x.0,
                    // A word that a number runs into starts after it and its hyphen (10-year-old).
                    None if is_letter(c) => {
                        let number_end = k.checked_sub(1).map_or(0, |k| text.nums[k].1);
                        let start = word_start(&text.s[..end]).max(number_end);
                        start + text.s[start..].chars().next().filter(|&c| joins(c)).map_or(0, char::len_utf8)
                    }
                    None => last,
                };
                Some(self.near(text, at, end, number.is_some()))
            })
            .collect()
    }

    /// The words from byte at, the nearest one first.
    fn after(&self, text: &Text, mut at: usize) -> Vec<Near> {
        (0..self.side)
            .map_while(|_| {
                let start = text.on(at);
                let c = text.s[start..].chars().next().filter(|_| !text.edge(at, start))?;
                let number = text.nums.get(text.nums.partition_point(|x| x.1 <= start)).filter(|x| x.0 <= start);
                at = match number {
                    Some(x) => x.1,
                    None if is_letter(c) => start + word_end(&text.s[start..]),
                    None => start + c.len_utf8(),
                };
                Some(self.near(text, start, at, number.is_some()))
            })
            .collect()
    }

    /// The word at bytes start..end.
    fn near(&self, text: &Text, start: usize, end: usize, number: bool) -> Near {
        let w = &text.s[start..end];
        let low = match w {
            _ if number || w.starts_with(|c: char| c.is_ascii_digit()) => NUMBER.into(),
            "’" | "‘" => "'".into(),
            "“" | "”" => "\"".into(),
            "–" => "—".into(),
            _ => w.to_lowercase().replace('’', "'"),
        };
        if let Some(class) = self.classes.get(&low) {
            let ending = tail(&low);
            return [low, ending, class.clone()];
        }
        if w.starts_with(char::is_uppercase) && text.inside(start) {
            return [NAME; 3].map(String::from);
        }
        let ending = tail(&low);
        let class = self.classes.get(&ending).cloned().unwrap_or(OTHER.into());
        [ending.clone(), ending, class]
    }
}

/// The last three letters of a word after a hyphen, -sym for a sign.
fn tail(w: &str) -> String {
    if !w.starts_with(char::is_alphabetic) {
        return "-sym".into();
    }
    format!("-{}", &w[w.char_indices().rev().nth(2).map_or(0, |x| x.0)..])
}

/// The text around a heteronym.
pub(crate) struct Text<'a> {
    pub(crate) s: &'a str,
    /// The written numbers of s (text/mod.rs Composed::marks).
    pub(crate) nums: &'a [(usize, usize)],
    pub(crate) classes: &'a Classes,
}

impl Text<'_> {
    /// Whether the space at bytes a..b holds a line break where a long text may be cut, which counts as the text edge.
    fn edge(&self, a: usize, b: usize) -> bool {
        (a..b).any(|i| self.s.as_bytes()[i] == b'\n' && cut_at(self.s, i, self.classes))
    }

    /// The bytes of the word at a..b with the quotes, brackets or stars around it (**read**), and with the space and
    /// the opening quote or star after it (have "arrived"). A bracket after it ends the phrase and stays out.
    fn unwrapped(&self, (a, b): (usize, usize)) -> (usize, usize) {
        let wraps = |c: char| WRAPS.contains(c);
        let (left, right) = (self.s[..a].trim_end_matches(wraps).len(), self.s[b..].trim_start_matches(wraps));
        if left < a && right.len() < self.s.len() - b {
            return (left, self.s.len() - right.len());
        }
        let next = self.s[b..].trim_start();
        let word = next.trim_start_matches(|c: char| wraps(c) && !BRACKETS.contains(c));
        let opening = next.len() < self.s.len() - b && word.starts_with(char::is_alphanumeric);
        (a, if opening && !self.edge(b, self.s.len() - next.len()) { self.s.len() - word.len() } else { b })
    }

    /// The end of the last word before byte at: whitespace and HTML tags do not count.
    fn back(&self, at: usize) -> usize {
        let mut before = self.s[..at].trim_end();
        while let Some(i) = tag_start(before) {
            before = before[..i].trim_end();
        }
        before.len()
    }

    /// The start of the next word from byte at.
    fn on(&self, at: usize) -> usize {
        let start = |i: usize| self.s.len() - self.s[i..].trim_start().len();
        let mut i = start(at);
        while let Some(e) = tag_end(self.s, i) {
            i = start(e);
        }
        i
    }

    /// Whether the word at byte start stands inside a sentence, where a capital marks a name.
    fn inside(&self, start: usize) -> bool {
        let before = &self.s[..self.back(start)];
        before.ends_with(|c| !OPENS.contains(c)) && !self.edge(before.len(), start)
    }
}

/// Whether c joins two letters into one word (don't, well-known).
fn joins(c: char) -> bool {
    matches!(c, '\'' | '’' | '-')
}

/// The first byte of the word that ends at the end of t: letters joined by single joins.
fn word_start(t: &str) -> usize {
    let mut at = t.len();
    loop {
        at = t[..at].trim_end_matches(is_letter).len();
        match t[..at].strip_suffix(joins) {
            Some(rest) if rest.ends_with(is_letter) => at = rest.len(),
            _ => return at,
        }
    }
}

/// The byte after the word that starts at the start of t (word_start).
fn word_end(t: &str) -> usize {
    let mut rest = t;
    loop {
        rest = rest.trim_start_matches(is_letter);
        match rest.strip_prefix(joins) {
            Some(r) if r.starts_with(is_letter) => rest = r,
            _ => return t.len() - rest.len(),
        }
    }
}
