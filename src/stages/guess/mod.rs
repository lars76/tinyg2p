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

    /// Read a lower-cased word with the CRF and the segmenter (crf_pick). A letter outside the alphabet reads empty.
    pub fn crf_read(&self, w: &[char]) -> Packed {
        if w.is_empty() || !self.crf.in_alphabet(w) {
            return Packed::empty();
        }
        // Only the segmenter gate reads the log probability, so without a segmenter the forward pass is left out.
        if self.compounds.is_none() {
            return self.crf_pick(w, &self.crf.best_labels(w), |piece| self.crf.best_labels(piece));
        }
        self.crf_pick(w, &self.crf.best(w), |piece| self.crf.best(piece))
    }

    /// The reading of crf_read for w, given r, the best reading of w, and best, which reads a piece. If r is below ln
    /// gate, w is split by the segmenter, and the split wins if ln gate plus the log probabilities of its pieces is
    /// above that of r, or if it is only at hyphens.
    pub fn crf_pick<'a>(&'a self, w: &[char], r: &Labels<'a>, best: impl Fn(&[char]) -> Labels<'a>) -> Packed {
        if let Some(c) = self.compounds.as_ref().filter(|c| r.log_prob < c.log_gate)
            && let Some(parts) = c.split(w, &self.crf.spelling.vowel_letters)
        {
            let (labels, stressed, log_prob) = combine(&parts, 1, c.log_gate, |piece| [best(piece)]).remove(0);
            // The split wins only above the whole reading. Its stress goes to the first or last stressed part.
            if log_prob > r.log_prob || parts.iter().all(|x| x.len() == 1) {
                let q = if c.stress_first { stressed.first() } else { stressed.last() };
                return self.stressed(&labels, w, q.copied());
            }
        }
        self.stressed(&r.labels, w, r.stress)
    }

    /// The phones of labels for the letters w, with the stress mark for the stressed letter q (join.rs
    /// add_stress_mark).
    pub(crate) fn stressed(&self, labels: &[&[Box<str>]], w: &[char], q: Option<usize>) -> Packed {
        add_stress_mark(labels, w, q.zip(self.marks.stress()), &self.stress_onsets, &self.crf.spelling.vowel_phones)
    }
}

/// A path of labels through the pieces of a split: the labels, the stressed letters and the log probability.
pub(crate) type Combo<'a> = (Vec<&'a [Box<str>]>, Vec<usize>, f64);

/// The n most probable paths through the parts of a split, from log probability start on. read gives the paths of each
/// piece, best first. The hyphen between two parts gets the empty label, so labels and stress stay aligned with w.
pub(crate) fn combine<'a, L: AsRef<[Labels<'a>]>>(
    parts: &[Vec<Vec<char>>],
    n: usize,
    start: f64,
    mut read: impl FnMut(&[char]) -> L,
) -> Vec<Combo<'a>> {
    let mut beam: Vec<Combo> = vec![(vec![], vec![], start)];
    for (h, part) in parts.iter().enumerate() {
        if h > 0 {
            beam.iter_mut().for_each(|b| b.0.push(&[][..]));
        }
        for piece in part {
            let rs = read(piece);
            let mut next = vec![];
            for (labels, stressed, lp) in &beam {
                for x in rs.as_ref() {
                    let st = stressed.iter().copied().chain(x.stress.map(|q| labels.len() + q)).collect();
                    next.push(([&labels[..], &x.labels[..]].concat(), st, lp + x.log_prob));
                }
            }
            next.sort_by(|a, b| b.2.total_cmp(&a.2));
            next.truncate(n);
            beam = next;
        }
    }
    beam
}
