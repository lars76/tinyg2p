//! Stage 4, lookup: the exception list by its key variants, and whether a reading takes in the dot of its key.

use crate::model::Language;
use crate::model::classes::{ACCENT, APOSTROPHE, UNIT};
use crate::model::respelled;
use crate::packed::Packed;
use crate::stages::scan::Key;
use crate::stages::shape::Caps;

/// w with its first letter lower-cased (E.g. to e.g.), or with upper upper-cased (sr. to Sr.), None if it is so
/// already.
pub(crate) fn first_case(w: &str, upper: bool) -> Option<String> {
    let mut cs = w.chars();
    let first = cs.next().filter(|c| if upper { c.is_lowercase() } else { c.is_uppercase() })?;
    Some(if upper { first.to_uppercase().chain(cs).collect() } else { first.to_lowercase().chain(cs).collect() })
}

impl Language {
    /// The exception entry of w as written, else of w lower-cased.
    pub(crate) fn entry(&self, w: &str) -> Option<&Packed> {
        self.exceptions.get(w).or_else(|| self.exceptions.get(&w.to_lowercase()))
    }

    /// Whether the reading of cache key raw takes in the dot at its end: that of a chain (z.B.) or of an exception key
    /// with one dot at its end (Dr.). On a line in capitals caps_text decides. A key held without its dot (Mr, Lkw)
    /// does not. An apostrophe at the end of an exception key is a letter of it (perche').
    pub(crate) fn takes_dot(&self, raw: &str) -> bool {
        let k = Key::new(raw, &self.classes);
        if k.text.ends_with(|c| self.classes.is(c, APOSTROPHE | ACCENT)) {
            return k.lead.is_empty()
                && (self.entry(&self.straight(k.text)).is_some() || self.typed_accent(k.text).is_some());
        }
        if k.dotted != "." {
            return k.dotted.len() > 1 && k.dotted.ends_with('.');
        }
        if k.caps {
            return match self.caps_text(k.text) {
                Caps::Empty => false,
                Caps::Entry(_) => true,
                Caps::Text(t) => self.takes_dot(&t),
            };
        }
        self.dotted_entry(&format!("{}.", self.straight(k.word))).is_some()
    }

    /// w, a word that ends in ', in lower case with the accent that the mark stands for, if a respell rule writes it so
    /// (sarà for sara'). A curly mark is more often the end of a quotation.
    pub(crate) fn typed_accent(&self, w: &str) -> Option<String> {
        Some(respelled(&self.respell, w.to_lowercase())).filter(|x| w.ends_with('\'') && !x.ends_with('\''))
    }

    /// The exception entry of k, a chain (z.B.) or a word with a unit mark at its end (N°): as written, with its first
    /// letter lower-cased (E.g.), or on a line in capitals in any case (E.G.).
    pub(crate) fn chain_entry(&self, k: &str, line: bool) -> Option<&Packed> {
        if !k.trim_end_matches('.').contains('.') && !k.ends_with(|c| self.classes.is(c, UNIT)) {
            return None;
        }
        let held = |k: String| self.exceptions.get(&k);
        let any_case = || self.exceptions.get(self.caps.get(&k.to_uppercase()).filter(|_| line)?);
        self.exceptions.get(k).or_else(|| first_case(k, false).and_then(held)).or_else(any_case)
    }

    /// The exception entry of key, a word and a dot, as written, else with the case of its first letter swapped.
    pub(crate) fn dotted_entry(&self, key: &str) -> Option<&Packed> {
        self.exceptions.get(key).or_else(|| self.exceptions.get(&self.swapped(key)?))
    }

    /// The key k of two or more letters and a dot with its first letter lower-cased (E.g. to e.g.), or upper-cased if k
    /// has no vowel letter (sr. to Sr., but not so. to So.).
    pub(crate) fn swapped(&self, k: &str) -> Option<String> {
        let letters = k.strip_suffix('.').unwrap_or(k);
        letters.chars().nth(1)?;
        first_case(k, false)
            .or_else(|| first_case(k, true).filter(|_| !self.crf.spelling.vowel_letter_in(letters.chars())))
    }
}
