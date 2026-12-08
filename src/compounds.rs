//! The compound segmenter, for a model with a compound section. word.rs calls it for a word whose CRF reading has a
//! probability below the gate. A word is cut at its hyphens, and each hyphen part is split by dynamic programming into
//! known parts (from the model file) and unknown parts (scored by a letter bigram model). The split is kept only if it
//! beats leaving the part whole.

use rustc_hash::{FxHashMap, FxHashSet};

/// The segmenter, built by load.rs.
pub struct Compounds {
    /// Known part to its log score + ln(1 - p_whole) + ln(1 - p_new).
    pub score: FxHashMap<Vec<char>, f64>,
    /// The onsets and codas of the known parts. An unknown part must start with one and end with the other.
    pub onsets: FxHashSet<Vec<char>>,
    pub codas: FxHashSet<Vec<char>>,
    /// Compound stress: true keeps the stress of the first stressed part, false that of the last.
    pub stress_first: bool,
    /// A hyphen part shorter than this stops the split of the whole word.
    pub min_hyphen_part: usize,
    /// The shortest unknown part, in letters.
    pub min_new: usize,
    /// ln p_whole, the prior of leaving a word whole.
    pub log_whole: f64,
    /// ln p_new + ln(1 - p_whole), added to the bigram score of an unknown part.
    pub log_new: f64,
    /// ln gate. The reader splits a word whose reading has a log probability below it.
    pub log_gate: f64,
    /// Suffixes that are not compound parts. A hyphen part whose split ends in one stays whole.
    pub suffixes: FxHashSet<Vec<char>>,
    /// Letter bigram counts, previous letter to next letter. The context * counts any letter.
    pub counts: FxHashMap<char, FxHashMap<char, i64>>,
    /// Per context the total count and the number of distinct next letters.
    pub totals: FxHashMap<char, (i64, i64)>,
    /// The number of distinct letters after * plus 1, the size of the uniform base distribution.
    pub symbols: f64,
}

/// The letters before the first vowel letter and after the last one. None if u has no vowel letter.
fn onset_coda<'a>(u: &'a [char], vowels: &FxHashSet<char>) -> Option<(&'a [char], &'a [char])> {
    let a = u.iter().position(|c| vowels.contains(c))?;
    let z = u.iter().rposition(|c| vowels.contains(c))?;
    Some((&u[..a], &u[z + 1..]))
}

impl Compounds {
    /// p(next | prev), Witten-Bell interpolated: uniform, then the * context, then prev. A context without counts
    /// keeps the estimate so far.
    fn prob(&self, prev: char, next: char) -> f64 {
        let mut p = 1.0 / self.symbols;
        for g in ['*', prev] {
            let Some(&(total, distinct)) = self.totals.get(&g) else { break };
            p = (*self.counts[&g].get(&next).unwrap_or(&0) as f64 + distinct as f64 * p) / ((total + distinct) as f64);
        }
        p
    }

    /// `out[k]` is the bigram log probability of `s[i..i + k]` as a whole word, from ^ (start) to $ (end).
    fn row(&self, s: &[char], i: usize) -> Vec<f64> {
        let (mut prev, mut acc, mut out) = ('^', 0.0, vec![]);
        for j in i..=s.len() {
            out.push(acc + libm::log(self.prob(prev, '$')));
            if j < s.len() {
                acc += libm::log(self.prob(prev, s[j]));
                prev = s[j];
            }
        }
        out
    }

    /// The best split of s into two or more parts of at least 2 letters, one of them known, and its log score.
    /// (-inf, None) if there is none.
    ///
    /// The dynamic program keeps two states per end position: no known part so far (0) or at least one (1).
    pub fn best_split(&self, s: &[char], vowels: &FxHashSet<char>) -> (f64, Option<Vec<Vec<char>>>) {
        let n = s.len();
        let mut best = vec![[f64::NEG_INFINITY; 2]; n + 1];
        let mut back: Vec<[Option<(usize, usize)>; 2]> = vec![[None, None]; n + 1];
        let mut rows: Vec<Option<Vec<f64>>> = vec![None; n];
        best[0][0] = 0.0;
        for j in 2..=n {
            for i in 0..j - 1 {
                if j == n && i == 0 {
                    continue;
                }
                let (v, new) = if let Some(&v) = self.score.get(&s[i..j]) {
                    (v, false)
                } else if j - i >= self.min_new
                    && onset_coda(&s[i..j], vowels)
                        .is_some_and(|(a, z)| self.onsets.contains(a) && self.codas.contains(z))
                {
                    if rows[i].is_none() {
                        rows[i] = Some(self.row(s, i));
                    }
                    (self.log_new + rows[i].as_ref().unwrap()[j - i], true)
                } else {
                    continue;
                };
                for known in 0..2 {
                    let to = if new { known } else { 1 };
                    if best[i][known] + v > best[j][to] {
                        best[j][to] = best[i][known] + v;
                        back[j][to] = Some((i, known));
                    }
                }
            }
        }
        if best[n][1] == f64::NEG_INFINITY {
            return (f64::NEG_INFINITY, None);
        }
        let (mut path, mut j, mut known) = (vec![], n, 1);
        while j > 0 {
            let i;
            (i, known) = back[j][known].unwrap();
            path.push(s[i..j].to_vec());
            j = i;
        }
        path.reverse();
        (best[n][1], Some(path))
    }

    /// The bigram log probability of s as one word.
    pub fn whole(&self, s: &[char]) -> f64 {
        self.row(s, 0)[s.len()]
    }

    /// Split w into hyphen parts, each split further into pieces, or None if w stays one piece.
    ///
    /// A hyphen part is split when its best split scores above ln p_whole + whole(part) and its last piece is not one
    /// of the suffixes.
    pub fn split(&self, w: &[char], vowels: &FxHashSet<char>) -> Option<Vec<Vec<Vec<char>>>> {
        let hyphen_parts: Vec<&[char]> = w.split(|&c| c == '-').collect();
        if hyphen_parts.len() > 1 && hyphen_parts.iter().any(|p| p.len() < self.min_hyphen_part) {
            return None;
        }
        let mut out = vec![];
        for p in hyphen_parts {
            let (v, path) = self.best_split(p, vowels);
            out.push(match path {
                Some(x) if v > self.log_whole + self.whole(p) && !self.suffixes.contains(&x[x.len() - 1]) => x,
                _ => vec![p.to_vec()],
            });
        }
        (out.len() > 1 || out[0].len() > 1).then_some(out)
    }
}
