//! Roman numerals of the number pass: Louis XIV, siglo XX. A numeral becomes words before the digits are read, by the
//! first rule whose words stand around it. Without such a rule it stays as written.

use crate::model::load::refuse;
use crate::stages::numbers::{Template, longest_first};
use crate::stages::rewritten;
use crate::stages::scan::{addresses, first_word, is_letter, space};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

/// The roman key of the numbers section.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RomanFile {
    sets: FxHashMap<String, String>,
    #[serde(default)]
    endings: FxHashMap<String, String>,
    #[serde(default)]
    joins: Vec<String>,
    #[serde(default)]
    dot: bool,
    rules: Vec<RuleFile>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct RuleFile {
    only: Vec<String>,
    to: Option<u32>,
    near: Vec<String>,
    before: Vec<String>,
    after: Vec<String>,
    sure: bool,
    say: Option<String>,
}

/// A set of words: words in any case, words with a capital, endings (-a), and whether it has any word with a capital
/// (*U) or a small letter (*l) first, any number (*0) or the place without a word (-). A point is a word too.
#[derive(Default)]
struct Set {
    lower: FxHashSet<String>,
    exact: FxHashSet<String>,
    endings: Vec<String>,
    title: bool,
    small: bool,
    digit: bool,
    none: bool,
}

impl Set {
    fn new(items: &str) -> Set {
        let mut set = Set::default();
        for w in items.split_whitespace() {
            match w {
                "-" => set.none = true,
                "*U" => set.title = true,
                "*l" => set.small = true,
                "*0" => set.digit = true,
                _ => {
                    if let Some(e) = w.strip_prefix('-') {
                        set.endings.push(e.into());
                    } else if w.contains(char::is_uppercase) {
                        set.exact.extend([w.to_string(), w.to_uppercase()]);
                    } else {
                        set.lower.insert(w.into());
                    }
                }
            }
        }
        set
    }

    fn has(&self, w: &str) -> bool {
        let low = || w.to_lowercase();
        self.none && w.is_empty()
            || self.title && w.starts_with(char::is_uppercase)
            || self.small && w.starts_with(char::is_lowercase)
            || self.digit && w.starts_with(|c: char| c.is_ascii_digit())
            || self.exact.contains(w)
            || self.lower.contains(&low())
            || self.endings.iter().any(|e| low().ends_with(e))
    }
}

/// A rule: the numerals it takes (only, and at most to), the sets of the words near, before and after the numeral
/// (empty: any word), and its text, None where the numeral stays as written.
struct Rule {
    only: Vec<String>,
    to: u32,
    near: Vec<usize>,
    before: Vec<usize>,
    after: Vec<usize>,
    sure: bool,
    say: Option<Template>,
}

/// The roman key, loaded. endings are longest first.
pub struct Roman {
    sets: Vec<Set>,
    endings: Vec<(String, Template)>,
    joins: Vec<String>,
    dot: bool,
    rules: Vec<Rule>,
}

/// A numeral of a text: its bytes and its text with its ending, its value and the template of its ending.
struct Numeral<'a> {
    a: usize,
    b: usize,
    text: &'a str,
    n: u32,
    ending: Option<&'a Template>,
}

/// The last word of s, with the point after it, and the bytes before it.
fn last_word(s: &str) -> (&str, usize) {
    let bare = s.strip_suffix('.').unwrap_or(s);
    let a = bare.trim_end_matches(is_letter).len();
    if a == bare.len() { ("", s.len()) } else { (&s[a..], a) }
}

impl Roman {
    /// template parses a template of the section (numbers.rs).
    pub fn new(f: RomanFile, template: &dyn Fn(&str) -> Result<Template, String>) -> Result<Roman, String> {
        let slot = |t: &str| {
            let t = template(t)?;
            refuse(t.len() != 2, || "model numbers roman: a text without its one slot".into())?;
            Ok::<_, String>(t)
        };
        let names: Vec<&String> = f.sets.keys().collect();
        let find = |xs: &[String]| -> Result<Vec<usize>, String> {
            let at = |x: &String| names.iter().position(|y| *y == x).ok_or(format!("model numbers roman: no set {x}"));
            xs.iter().map(at).collect()
        };
        let endings = f.endings.iter().map(|(k, t)| Ok((k.clone(), slot(t)?)));
        let endings = longest_first(endings.collect::<Result<Vec<_>, String>>()?);
        refuse(endings.iter().any(|x| x.0.is_empty()) || f.joins.iter().any(String::is_empty), || {
            "model numbers roman: an empty ending or join".into()
        })?;
        let rule = |r: &RuleFile| {
            Ok::<_, String>(Rule {
                only: r.only.clone(),
                to: r.to.unwrap_or(u32::MAX),
                near: find(&r.near)?,
                before: find(&r.before)?,
                after: find(&r.after)?,
                sure: r.sure,
                say: r.say.as_deref().map(slot).transpose()?,
            })
        };
        Ok(Roman {
            rules: f.rules.iter().map(rule).collect::<Result<_, _>>()?,
            sets: names.iter().map(|k| Set::new(&f.sets[*k])).collect(),
            endings,
            joins: f.joins,
            dot: f.dot,
        })
    }

    /// s with its Roman numerals as words, and per numeral its bytes in s and in the new text, None if none reads.
    /// value gives the value of a numeral, money tells whether a text starts with an amount, fill writes a number by a
    /// template.
    pub fn rewrite(
        &self,
        s: &str,
        value: &dyn Fn(&str) -> Option<u32>,
        money: &dyn Fn(&str) -> bool,
        fill: &dyn Fn(&Template, u32) -> Option<String>,
    ) -> Option<(String, Vec<[usize; 4]>)> {
        let found = self.numerals(s, value, money);
        let kept = if found.is_empty() { vec![] } else { addresses(s, |_| false) };
        let mut edits = vec![];
        // The numerals of a list share the words around it (siglos XIX y XX).
        for list in found.chunk_by(|x, y| self.joins.iter().any(|j| *j == s[x.b..y.a])) {
            let (first, last) = (&list[0], &list[list.len() - 1]);
            if kept.get(kept.partition_point(|k| k.1 <= first.a)).is_some_and(|k| k.0 < last.b) {
                continue;
            }
            let single = list.iter().all(|x| x.text.len() == 1);
            // A list reads as a whole or not at all (I-III).
            let words = list.iter().map(|x| {
                let (say, noun) = match self.rule(s, x, (first.a, last.b, single), value) {
                    Some(r) => (r.say.as_ref()?, !r.after.is_empty()),
                    None => (x.ending?, false),
                };
                Some((x.a, x.b + self.point(&s[x.b..], noun), fill(say, x.n)?))
            });
            edits.extend(words.collect::<Option<Vec<_>>>().unwrap_or_default());
        }
        (!edits.is_empty()).then(|| rewritten(s, &edits))
    }

    /// The byte of the point of an ordinal at the start of rest, if the section has such points and the sentence goes
    /// on after it (Ludwig XIV. war, im II. Weltkrieg).
    fn point(&self, rest: &str, noun: bool) -> usize {
        let on = |r: &str| match r.strip_prefix(space) {
            Some(r) => noun || r.starts_with(char::is_lowercase),
            None => r.starts_with([',', ';', ')']),
        };
        usize::from(self.dot && rest.strip_prefix('.').is_some_and(on))
    }

    /// The numerals of s that stand as words of their own. A letter may follow only after an apostrophe (Henry VIII's).
    fn numerals<'a>(
        &'a self,
        s: &'a str,
        value: &dyn Fn(&str) -> Option<u32>,
        money: &dyn Fn(&str) -> bool,
    ) -> Vec<Numeral<'a>> {
        let mut out: Vec<Numeral> = vec![];
        let mut end = 0;
        for (a, c) in s.char_indices() {
            if a < end || !c.is_ascii_uppercase() {
                continue;
            }
            let b = s[a..].find(|c: char| !c.is_ascii_uppercase()).map_or(s.len(), |k| a + k);
            end = b;
            let (head, rest) = (&s[..a], &s[b..]);
            let joined = || out.last().is_some_and(|x| self.joins.iter().any(|j| *j == s[x.b..a]));
            let free = head.chars().next_back().is_none_or(|c| c.is_whitespace() || "([{«‹„“‚‘\"'’-–—¿¡".contains(c));
            let Some(n) = value(&s[a..b]).filter(|_| free || joined()) else { continue };
            let whole = |r: &str| !r.starts_with(is_letter);
            let ending = self.endings.iter().find(|(e, _)| rest.strip_prefix(e.as_str()).is_some_and(whole));
            let rest = &rest[ending.map_or(0, |e| e.0.len())..];
            let inner = rest.strip_prefix(['\'', '’', '´', '`']).is_some_and(|r| first_word(r).chars().count() > 1);
            let point = rest.strip_prefix('.').is_some_and(|r| r.starts_with(is_letter));
            if whole(rest) && !inner && !point && !money(rest) {
                let b = s.len() - rest.len();
                out.push(Numeral { a, b, text: &s[a..b], n, ending: ending.map(|e| &e.1) });
            }
        }
        out
    }

    /// The first rule that fits numeral x and the words around its list, bytes a..b of s. A numeral with an ending fits
    /// only a rule that leaves it as written. A list of one-letter numerals (single), one joined by a hyphen, and one
    /// before a word in capitals (XI JINPING) need a rule that is sure.
    fn rule(
        &self,
        s: &str,
        x: &Numeral,
        (a, b, single): (usize, usize, bool),
        value: &dyn Fn(&str) -> Option<u32>,
    ) -> Option<&Rule> {
        let hyphen = ['-', '–', '—'];
        let head = s[..a].strip_suffix(|c: char| space(c) || "-'’".contains(c)).unwrap_or("");
        let (before, mut at) = last_word(head);
        let rest = s[b..].strip_prefix('.').filter(|_| self.dot).unwrap_or(&s[b..]);
        let after = first_word(rest.strip_prefix(space).or(rest.strip_prefix(hyphen)).unwrap_or(""));
        // One letter with a point before a capital may be an initial (Charles V. Smith): the point counts as a word.
        let title = |r: &str| r.strip_prefix(space).is_some_and(|r| r.starts_with(char::is_uppercase));
        let initial = x.text.len() == 1 && s[b..].strip_prefix('.').is_some_and(title);
        let capitals = after.chars().count() > 1 && after.chars().all(char::is_uppercase) && value(after).is_none();
        let weak = single
            || capitals
            || s[..a].ends_with(hyphen)
            || rest.strip_prefix(hyphen).is_some_and(|r| r.starts_with(is_letter));
        let fits = |sets: &[usize], w: &str| sets.is_empty() || sets.iter().any(|&k| self.sets[k].has(w));
        // The nearest word of any near list, in the four words before the word before, not past the sentence.
        let mut near = None;
        for _ in 0..4 {
            let (w, k) = last_word(head[..at].trim_end_matches([' ', '-', '“', '”', '"', '\u{a0}']));
            if w.is_empty() || w.len() > 4 && w.ends_with('.') {
                break;
            }
            if self.rules.iter().any(|r| !r.near.is_empty() && fits(&r.near, w)) {
                near = Some(w);
                break;
            }
            at = k;
        }
        self.rules.iter().find(|r| {
            (r.say.is_none() || x.ending.is_none() && (r.sure || !weak))
                && x.n <= r.to
                && (r.only.is_empty() || r.only.iter().any(|w| w == x.text))
                && fits(&r.before, before)
                && (fits(&r.after, after) || initial && fits(&r.after, "."))
                && (r.near.is_empty() || near.is_some_and(|w| fits(&r.near, w)))
        })
    }
}
