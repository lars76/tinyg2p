//! Stage 7, join: the readings of the parts of one word become one reading with one stress mark. A host keeps a vowel
//! before its enclitic (kept_vowel, kept_before_ending).

use crate::model::Language;
use crate::packed::Packed;
use rustc_hash::FxHashSet;

/// Flatten labels into phones and insert the mark of stress = (letter, mark) before the onset of the first vowel phone
/// of that letter's label. No mark when stress is None or the label has no vowel phone.
pub fn add_stress_mark(
    labels: &[&[Box<str>]],
    letters: &[char],
    stress: Option<(usize, &str)>,
    stress_onsets: &FxHashSet<Vec<String>>,
    vowels: &FxHashSet<String>,
) -> Packed {
    let mut flat: Vec<&str> = vec![];
    let (mut at, mut lo) = (None, 0);
    for (i, ph) in labels.iter().enumerate() {
        if stress.is_some_and(|s| s.0 == i) {
            at = ph.iter().position(|p| vowels.contains(&**p)).map(|k| flat.len() + k);
        }
        // A hyphen among letters starts a word, so the onset never reaches across it (check-in tʃɛkˈɪn).
        if at.is_none() && letters.get(i) == Some(&'-') {
            lo = flat.len();
        }
        flat.extend(ph.iter().map(|x| &**x));
    }
    if let (Some(at), Some((_, mark))) = (at, stress) {
        flat.insert(onset(&flat, at, lo, stress_onsets, vowels), mark);
    }
    Packed::new(flat)
}

pub(crate) fn onset(
    flat: &[&str],
    at: usize,
    lo: usize,
    stress_onsets: &FxHashSet<Vec<String>>,
    vowels: &FxHashSet<String>,
) -> usize {
    let mut k = at;
    while k > lo && !vowels.contains(flat[k - 1]) {
        k -= 1;
    }
    // The mark goes before the longest run of consonant phones before the vowel that is in stress_onsets. If only
    // consonants precede the vowel in the word, it goes at the start.
    let held = |q: usize| stress_onsets.contains(&flat[q..at].iter().map(|p| p.to_string()).collect::<Vec<_>>());
    if k == lo { lo } else { (k..at).find(|&q| held(q)).unwrap_or(at) }
}

impl Language {
    /// The host before its enclitic with its last written vowel read, if the letters after that vowel are silent and
    /// the host ends in two consonant phones and a consonant follows (French semblent-ils sɑ̃blətil, restent-elles
    /// ʁɛstətɛl), else None. The consonant is the liaison phone if a form rule fired, else the first phone of the
    /// clitic.
    pub(crate) fn kept_before_ending(
        &self,
        key: &str,
        base: &Packed,
        host: &Packed,
        form: bool,
        clitic_key: &str,
        clitic: &Packed,
    ) -> Option<Packed> {
        let spelling = &self.crf.spelling;
        let letters: Vec<char> = key.to_lowercase().chars().collect();
        let j = letters.iter().rposition(|c| spelling.vowel_letters.contains(c))?;
        if j + 1 == letters.len() || !self.crf.in_alphabet(&letters) || !self.two_consonants(base) {
            return None;
        }
        if self.crf.best_labels(&letters).labels[j..].iter().any(|y| !y.is_empty()) {
            return None;
        }
        let (own, formed): (Vec<&str>, Vec<&str>) = (base.phones().collect(), host.phones().collect());
        let last = letters[letters.len() - 1];
        // The liaison phone after the vowel: the one the form added, or that of the last letter if base ends in it.
        let liaison: Vec<&str> = if formed.len() > own.len() && formed.starts_with(&own) {
            formed[own.len()..].to_vec()
        } else if formed != own {
            return None;
        } else if let Some(p) = self.context.liaison.get(&last).filter(|q| {
            form && self.marks.edge(clitic, false).is_some_and(|p| spelling.vowel(p))
                && self.marks.edge(base, true) == Some(q.as_str())
        }) {
            vec![p.as_str()]
        } else {
            vec![]
        };
        let next = liaison.first().copied().or(self.marks.edge(clitic, false))?;
        if spelling.vowel(next) {
            return None;
        }
        let host = letters[..=j].iter().copied().chain((!liaison.is_empty()).then_some(last));
        let label = self.vowel_label(host, clitic_key, j)?;
        Some(Packed::new(own.iter().copied().chain(label.iter().map(|p| &**p)).chain(liaison)))
    }

    /// The phones between a host and its enclitic: the last vowel letter of a host that ends in two consonant phones,
    /// before a consonant (French semble-t-il sɑ̃blətil, montre-le, but aime-t-il ɛmtil), else none.
    pub(crate) fn kept_vowel(&self, key: &str, host: &Packed, clitic_key: &str, clitic: &Packed) -> Packed {
        let spelling = &self.crf.spelling;
        let host_key = key.to_lowercase();
        let before = self.marks.edge(clitic, false).is_some_and(|p| !spelling.vowel(p));
        if !self.two_consonants(host)
            || !before
            || !host_key.chars().next_back().is_some_and(|c| spelling.vowel_letters.contains(&c))
        {
            return Packed::empty();
        }
        match self.vowel_label(host_key.chars(), clitic_key, host_key.chars().count() - 1) {
            Some(label) => Packed::new(label),
            None => Packed::empty(),
        }
    }

    /// Whether the reading r ends in two consonant phones, its marks left out (kept_before_ending, kept_vowel).
    fn two_consonants(&self, r: &Packed) -> bool {
        let mut end = r.phones().rev().filter(|p| !self.marks.is(p));
        (0..2).all(|_| end.next().is_some_and(|p| !self.crf.spelling.vowel(p)))
    }

    /// The label of letter j of host and clitic_key as the CRF reads them, if it holds a vowel phone.
    fn vowel_label(&self, host: impl Iterator<Item = char>, clitic_key: &str, j: usize) -> Option<&[Box<str>]> {
        let word: Vec<char> = host.chain(clitic_key.to_lowercase().chars().filter(|&c| c != '-')).collect();
        if !self.crf.in_alphabet(&word) {
            return None;
        }
        let label = self.crf.best_labels(&word).labels[j];
        label.iter().any(|p| self.crf.spelling.vowel(p)).then_some(label)
    }

    /// Join the readings of the parts of one word. The marks of the first marked part (stress_first) or the last are
    /// kept.
    pub(crate) fn join(&self, parts: &[Packed]) -> Packed {
        self.join_with(parts, self.compounds.as_ref().is_some_and(|c| c.stress_first))
    }

    /// join, with first in place of stress_first.
    pub(crate) fn join_with(&self, parts: &[Packed], first: bool) -> Packed {
        let mut stressed = (0..parts.len()).filter(|&i| self.marks.marked(&parts[i]));
        self.join_at(parts, if first { stressed.next() } else { stressed.next_back() })
    }

    /// Join the readings of the parts of one word and keep only the marks of part keep.
    pub(crate) fn join_at(&self, parts: &[Packed], keep: Option<usize>) -> Packed {
        let marks = &self.marks;
        Packed::new(
            parts.iter().enumerate().flat_map(|(i, r)| r.phones().filter(move |p| !marks.is(p) || Some(i) == keep)),
        )
    }
}
