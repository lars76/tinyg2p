//! The stages of a reading: scan (text to tokens), shape (what kind of piece), segment (cut into pieces), lookup
//! (the exception list), guess (the letter CRF), join (one reading from parts) and context (between words). The file
//! headers number them in this order. The numbers name the concerns, not the order of calls: the rules of shape.rs
//! call lookup, segment and join where they need them.
//!
//! Before the scan, roman, numbers and spell rewrite the text (text/mod.rs Composed::numbered). heteronym picks the
//! reading of a word by its sentence, before the context rules.
//!
//! word and spread read one token by the priority list of shape.rs.

pub(crate) mod context;
pub(crate) mod guess;
pub(crate) mod heteronym;
pub(crate) mod join;
pub(crate) mod lookup;
pub(crate) mod numbers;
pub(crate) mod roman;
pub(crate) mod scan;
pub(crate) mod segment;
pub(crate) mod shape;
pub(crate) mod spell;

use crate::dist::{Dist, Fast, Spread};
use crate::model::Language;
use crate::packed::Packed;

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

impl Language {
    /// Read one word. raw is a cache key (scan.rs Token::key), so it may carry dots and marks.
    pub fn word(&self, raw: &str) -> Packed {
        self.reading(&Fast, raw)
    }

    /// The n most probable readings of a word as word reads it, with their probabilities (dist.rs).
    pub fn spread(&self, raw: &str, n: usize) -> Dist {
        self.reading(&Spread(n), raw)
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
