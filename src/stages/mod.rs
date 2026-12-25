//! The stages of a reading, numbered 1 to 9 in the file headers: scan, shape, segment, lookup, guess, decide, join,
//! output, context. The numbers name concerns, not the order of calls. decide and output run only in a run model.
//! Before the scan, roman, numbers, the bracketed readings (runs.rs glosses) and spell rewrite the text (text/mod.rs
//! Composed::numbered). heteronym picks a reading by the sentence before the context rules.

pub(crate) mod context;
pub(crate) mod decide;
pub(crate) mod guess;
pub(crate) mod heteronym;
pub(crate) mod join;
pub(crate) mod lookup;
pub(crate) mod numbers;
pub(crate) mod output;
pub(crate) mod roman;
pub(crate) mod run;
pub(crate) mod scan;
pub(crate) mod segment;
pub(crate) mod shape;
pub(crate) mod spell;
pub(crate) mod weighted;

use crate::dist::{Dist, Fast, Mode, Spread};
use crate::model::runs::RunUnits;
use crate::model::{Foreign, Language};
use crate::packed::Packed;
use crate::stages::heteronym::Text;

/// s with bytes a..b written as w for each edit (a, b, w), and per edit [a, b, start, end], its bytes in s and in the
/// new text.
pub(crate) fn rewritten(s: &str, edits: &[(usize, usize, String)]) -> (String, Vec<[usize; 4]>) {
    let (mut out, mut spans, mut last) = (String::new(), vec![], 0);
    for (a, b, w) in edits {
        out.push_str(&s[last..*a]);
        spans.push([*a, *b, out.len(), out.len() + w.len()]);
        out.push_str(w);
        last = *b;
    }
    out.push_str(&s[last..]);
    (out, spans)
}

/// The least number of readings of a word that p sums over (Language::spread).
pub(crate) const BEAM: usize = 4;

impl Language {
    /// Read one word. raw is a cache key (scan.rs Token::key), so it may carry dots and marks.
    pub fn word(&self, raw: &str) -> Packed {
        match &self.runs {
            Some(u) => u.read(raw),
            None => match Foreign::reader(&self.foreign, raw) {
                Some(x) => x.foreign_word(raw, false).0,
                None => self.reading(&Fast, raw),
            },
        }
    }

    /// The reading of w, a foreign word of another model, in NFKC (ＡＢＣ as ABC), as ipa reads it alone on a line. Empty if
    /// a part has none. A word of one letter reads by its name (A eɪ, not the article). With its probability if spread.
    pub fn foreign_word(&self, w: &str, spread: bool) -> (Packed, f64) {
        use unicode_normalization::UnicodeNormalization;
        let w: String = w.nfkc().collect();
        let mut cs = w.chars();
        if let (Some(c), None) = (cs.next(), cs.next())
            && let Some(r) = self.spell(&c.to_uppercase().to_string(), 1)
        {
            return (r, 1.0);
        }
        let (mut phones, mut p): (Vec<String>, f64) = (vec![], 1.0);
        for t in scan::scan(&w, self, &[]) {
            let key = t.key(&w);
            let heteronym = self.heteronyms.as_ref().and_then(|h| {
                let text = Text { s: &w, nums: &[], classes: &self.classes };
                Some(h.choose(h.find(&key, &self.classes)?, &text, (t.start, t.end)).swap_remove(0))
            });
            let (r, q) = match heteronym {
                Some((r, q)) => (r.clone(), q),
                None if spread => self.spread(&key, 1).0.0.swap_remove(0),
                None => (self.word(&key), 1.0),
            };
            if r.is_empty() {
                return (r, 1.0);
            }
            p *= q;
            phones.extend((!phones.is_empty()).then(|| " ".to_string()));
            phones.extend(r.phones().map(str::to_string));
        }
        (Packed::new(&phones), p)
    }

    /// The n most probable readings of a word with their probabilities, at least BEAM. Some become the same in context,
    /// so read cuts them to k only then, and p hardly depends on k. A run has one reading and its units, each with its
    /// own n readings.
    pub fn spread(&self, raw: &str, n: usize) -> (Dist, Option<RunUnits>) {
        match &self.runs {
            Some(u) => {
                let (r, units) = u.read_units(raw, n);
                (Spread(n).sure(r), Some(units))
            }
            None => match Foreign::reader(&self.foreign, raw) {
                Some(x) => (Dist(vec![x.foreign_word(raw, true)]), None),
                None => (self.reading(&Spread(n.max(BEAM)), raw), None),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rewritten;

    #[test]
    fn edits_and_their_bytes() {
        let edits = [(0, 1, "six".to_string()), (4, 5, "a".to_string())];
        assert_eq!(rewritten("6 é5 x", &edits), ("six éa x".into(), vec![[0, 1, 0, 3], [4, 5, 6, 7]]));
        assert_eq!(rewritten("é", &[]), ("é".into(), vec![]));
    }
}
