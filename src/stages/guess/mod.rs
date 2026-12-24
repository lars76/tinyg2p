//! Stage 5, guess: the reading of a piece without a row, by the letter CRF (crf.rs with features.rs).

pub(crate) mod crf;
pub(crate) mod features;
pub(crate) mod known;

use crate::model::Language;
use crate::packed::Packed;
use crate::stages::join::add_stress_mark;
use crf::Labels;
use unicode_normalization::UnicodeNormalization;

impl Language {
    /// Map each character into the alphabet and keep its case. A character that is no letter of the alphabet becomes
    /// its letters in transliteration (ł to l), else its NFKD decomposition (é to e). Letters outside the alphabet are
    /// dropped.
    pub(crate) fn transliterate(&self, word: &str) -> String {
        let abc = &self.crf.index;
        let mut out = String::new();
        for u in word.chars() {
            let l = u.to_lowercase();
            if l.len() == 1 && abc.contains_key(&l.clone().next().unwrap()) {
                out.push(u);
                continue;
            }
            for c in l {
                match self.transliteration.get(&c) {
                    Some(t) => out.extend(t.chars().filter(|x| abc.contains_key(x))),
                    None => out.extend(c.nfkd().filter(|x| abc.contains_key(x))),
                }
            }
        }
        out
    }

    /// Whether word holds a vowel letter of the alphabet once transliterated.
    pub(crate) fn has_vowel_letter(&self, word: &str) -> bool {
        self.crf.spelling.vowel_letter_in(self.transliterate(word).chars())
    }

    /// Read a lower-cased word with the CRF and the segmenter. A letter outside the alphabet reads empty. A word whose
    /// best reading has a log probability below ln gate is split, and the joined parts win if ln gate plus their log
    /// probabilities is above that of the whole word.
    pub fn crf_read(&self, w: &[char]) -> Packed {
        if w.is_empty() || !self.crf.in_alphabet(w) {
            return Packed::empty();
        }
        // Only the segmenter reads the log probability, so without one the forward pass is left out.
        let Some(c) = &self.compounds else { return self.stressed(w, &self.crf.best_labels(w)) };
        let whole = self.crf.best(w);
        if whole.log_prob < c.log_gate
            && let Some(parts) = c.split(w, &self.crf.spelling.vowel_letters)
        {
            let read: Vec<Labels> = parts.iter().map(|p| self.crf.best(p)).collect();
            if c.log_gate + read.iter().map(|x| x.log_prob).sum::<f64>() > whole.log_prob {
                return self.join(&parts.iter().zip(&read).map(|(p, x)| self.stressed(p, x)).collect::<Vec<_>>());
            }
        }
        self.stressed(w, &whole)
    }

    /// The phones of the labels x of the letters w, with the stress mark (join.rs add_stress_mark).
    pub(crate) fn stressed(&self, w: &[char], x: &Labels) -> Packed {
        let (mark, vowels) = (x.stress.zip(self.marks.stress()), &self.crf.spelling.vowel_phones);
        add_stress_mark(&x.labels, w, mark, &self.stress_onsets, vowels)
    }
}
