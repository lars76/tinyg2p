//! The lattice: the cheapest cut of a string into pieces (best_path), with the pieces from a source of edges (Edges).
//! The compound segmenter (Parts) uses it, which cuts a word only where its CRF reading has a probability below the
//! gate (guess/mod.rs crf_pick).
//!
//! The compound segmenter cuts a word at its hyphens, and splits each hyphen part into known parts (from the model
//! file) and unknown parts (scored by a letter bigram model). The split is kept only if it beats leaving the part
//! whole. A cost is a negated log score, so the comparisons and sums are those of the scores, negated exactly.

use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

/// Where the pieces of a lattice come from.
pub(crate) trait Edges {
    /// The letters of the string to cut.
    fn len(&self) -> usize;
    /// The longest piece in letters.
    fn longest(&self) -> usize;
    /// The cost of the letters i..j as one piece and its moves (from, to) between the states of a cut. None if no
    /// piece.
    fn edge(&mut self, i: usize, j: usize) -> Option<(f64, &'static [(usize, usize)])>;
    /// The state a whole cut must end in.
    const END: usize;
}

/// The cheapest cut of the string of edges into pieces, as letter ranges, with its cost. A cut goes from state 0 to
/// Edges::END. Of two cuts of one cost the one whose last piece starts earliest wins, and so on back.
pub(crate) fn best_path<E: Edges>(edges: &mut E) -> Option<(f64, Vec<(usize, usize)>)> {
    let n = edges.len();
    let mut best = vec![[f64::INFINITY; 2]; n + 1];
    let mut back = vec![[(0, 0); 2]; n + 1];
    best[0][0] = 0.0;
    for i in 0..n {
        if best[i] == [f64::INFINITY; 2] {
            continue;
        }
        for j in i + 1..=n.min(i + edges.longest()) {
            let Some((cost, moves)) = edges.edge(i, j) else { continue };
            for &(state, to) in moves {
                if best[i][state] + cost < best[j][to] {
                    best[j][to] = best[i][state] + cost;
                    back[j][to] = (i, state);
                }
            }
        }
    }
    let mut state = E::END;
    let cost = best[n][state];
    if cost == f64::INFINITY {
        return None;
    }
    let (mut path, mut j) = (vec![], n);
    while j > 0 {
        let i;
        (i, state) = back[j][state];
        path.push((i, j));
        j = i;
    }
    path.reverse();
    Some((cost, path))
}

/// The edges of a compound split of s: a known part by its score, an unknown part by the bigram model if it has a known
/// onset and coda. The states: no known part so far (0) or at least one (1). A split needs one.
struct Parts<'a> {
    c: &'a Compounds,
    s: &'a [char],
    vowels: &'a FxHashSet<char>,
    /// Per start the bigram row (Compounds::row), made on first use.
    rows: Vec<Option<Vec<f64>>>,
}

impl Edges for Parts<'_> {
    fn len(&self) -> usize {
        self.s.len()
    }

    fn longest(&self) -> usize {
        self.s.len()
    }

    const END: usize = 1;

    fn edge(&mut self, i: usize, j: usize) -> Option<(f64, &'static [(usize, usize)])> {
        let (c, s) = (self.c, self.s);
        if j - i < 2 || i == 0 && j == s.len() {
            return None;
        }
        if let Some(&v) = c.score.get(&s[i..j]) {
            return Some((-v, &[(0, 1), (1, 1)]));
        }
        // An unknown part starts with a known onset, the letters before its first vowel letter, and ends with a coda.
        let (u, vowel) = (&s[i..j], |x: &char| self.vowels.contains(x));
        let (a, z) = u.iter().position(vowel).zip(u.iter().rposition(vowel)).filter(|_| u.len() >= c.min_new)?;
        if !c.onsets.contains(&u[..a]) || !c.codas.contains(&u[z + 1..]) {
            return None;
        }
        let row = self.rows[i].get_or_insert_with(|| c.row(s, i));
        Some((-(c.log_new + row[j - i]), &[(0, 0), (1, 1)]))
    }
}

/// The segmenter (Compounds::new).
pub struct Compounds {
    /// Known part to its log score + ln(1 - p_whole) + ln(1 - p_new).
    score: FxHashMap<Vec<char>, f64>,
    /// The onsets and codas of the known parts. An unknown part must start with one and end with the other.
    onsets: FxHashSet<Vec<char>>,
    codas: FxHashSet<Vec<char>>,
    /// Compound stress: true keeps the stress of the first stressed part, false that of the last.
    pub(crate) stress_first: bool,
    /// A hyphen part shorter than this stops the split of the whole word.
    min_hyphen_part: usize,
    /// The shortest unknown part, in letters.
    min_new: usize,
    /// ln p_whole, the prior of leaving a word whole.
    log_whole: f64,
    /// ln p_new + ln(1 - p_whole), added to the bigram score of an unknown part.
    log_new: f64,
    /// ln gate. The reader splits a word whose reading has a log probability below it.
    pub(crate) log_gate: f64,
    /// Suffixes that are not compound parts. A hyphen part whose split ends in one stays whole.
    suffixes: FxHashSet<Vec<char>>,
    /// Letter bigram counts, previous letter to next letter. The context * counts any letter.
    counts: FxHashMap<char, FxHashMap<char, i64>>,
    /// Per context the total count and the number of distinct next letters.
    totals: FxHashMap<char, (i64, i64)>,
    /// The number of distinct letters after * plus 1, the size of the uniform base distribution.
    symbols: f64,
}

/// The compound section of the model file. A field without a comment here is the same as in Compounds.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompoundFile {
    /// `[part, log score]` of the known parts.
    parts: Vec<(String, f64)>,
    /// Letter bigram counts, previous to next letter. ^ is the word start, $ the word end, the context * counts any
    /// letter.
    bigram: FxHashMap<char, FxHashMap<char, i64>>,
    stress_first: bool,
    /// The prior of leaving a word whole.
    p_whole: f64,
    /// The share of unknown parts.
    p_new: f64,
    /// The segmenter runs when the CRF reading has a probability below the gate.
    gate: f64,
    onsets: FxHashSet<String>,
    codas: FxHashSet<String>,
    min_hyphen_part: usize,
    min_new: usize,
    #[serde(default)]
    suffixes: Vec<String>,
}

impl Compounds {
    /// The compound section as the log scores of Compounds, or an Err that names the fault.
    pub(crate) fn new(c: CompoundFile) -> Result<Compounds, String> {
        let p = [("p_whole", c.p_whole), ("p_new", c.p_new), ("gate", c.gate)];
        if let Some((name, x)) = p.iter().find(|x| !(0.0..=1.0).contains(&x.1)) {
            return Err(format!("model compound {name} {x}: not a probability from 0 to 1"));
        }
        // An empty hyphen part (ab--cd) is no piece only because it is shorter than min_hyphen_part (split).
        if c.min_hyphen_part == 0 {
            return Err("model compound min_hyphen_part 0: a hyphen part has at least one letter".into());
        }
        // An empty row or a negative count would make a probability of prob 0 / 0 or below 0.
        if let Some(h) = c.bigram.iter().find(|(_, v)| v.is_empty() || v.values().any(|&n| n < 0)).map(|x| x.0) {
            return Err(format!("model compound bigram {h}: an empty row or a negative count"));
        }
        let a = libm::log(1.0 - c.p_whole);
        let b = libm::log(1.0 - c.p_new);
        let score = c.parts.into_iter().map(|(u, v)| (u.chars().collect(), v + a + b)).collect();
        let total = |(&h, v): (&char, &FxHashMap<char, i64>)| {
            let sum = v.values().try_fold(0i64, |s, &n| s.checked_add(n));
            Ok((h, (sum.ok_or_else(|| format!("model compound bigram {h}: a sum past {}", i64::MAX))?, v.len() as i64)))
        };
        let totals = c.bigram.iter().map(total).collect::<Result<_, String>>()?;
        let symbols = c.bigram.get(&'*').map(|x| x.len()).ok_or("model compound bigram: no row for any letter (*)")?;
        let symbols = symbols as f64 + 1.0;
        Ok(Compounds {
            score,
            onsets: c.onsets.iter().map(|x| x.chars().collect()).collect(),
            codas: c.codas.iter().map(|x| x.chars().collect()).collect(),
            stress_first: c.stress_first,
            min_hyphen_part: c.min_hyphen_part,
            min_new: c.min_new,
            log_whole: libm::log(c.p_whole),
            log_new: libm::log(c.p_new) + a,
            log_gate: libm::log(c.gate),
            suffixes: c.suffixes.iter().map(|x| x.chars().collect()).collect(),
            counts: c.bigram,
            totals,
            symbols,
        })
    }

    /// p(next | prev), Witten-Bell interpolated: uniform, then the * context, then prev.
    fn prob(&self, prev: char, next: char) -> f64 {
        let mut p = 1.0 / self.symbols;
        for g in ['*', prev] {
            let Some(&(total, distinct)) = self.totals.get(&g) else { break };
            // In f64: the load checks only that total fits i64 (new).
            p = (*self.counts[&g].get(&next).unwrap_or(&0) as f64 + distinct as f64 * p)
                / (total as f64 + distinct as f64);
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

    /// The best split of s into two or more parts, one of them known, and its log score, if there is one.
    pub fn best_split(&self, s: &[char], vowels: &FxHashSet<char>) -> Option<(f64, Vec<Vec<char>>)> {
        let mut parts = Parts { c: self, s, vowels, rows: vec![None; s.len()] };
        let (cost, path) = best_path(&mut parts)?;
        Some((-cost, path.into_iter().map(|(i, j)| s[i..j].to_vec()).collect()))
    }

    /// The bigram log probability of s as one word.
    pub fn whole(&self, s: &[char]) -> f64 {
        self.row(s, 0)[s.len()]
    }

    /// Split w into hyphen parts, each split further into pieces, or None if w stays one piece. A hyphen part is split
    /// when that scores above ln p_whole + whole(part) and its last piece is none of the suffixes.
    pub fn split(&self, w: &[char], vowels: &FxHashSet<char>) -> Option<Vec<Vec<Vec<char>>>> {
        let hyphen_parts: Vec<&[char]> = w.split(|&c| c == '-').collect();
        if hyphen_parts.len() > 1 && hyphen_parts.iter().any(|p| p.len() < self.min_hyphen_part) {
            return None;
        }
        let mut out = vec![];
        for p in hyphen_parts {
            out.push(match self.best_split(p, vowels) {
                Some((v, x)) if v > self.log_whole + self.whole(p) && !self.suffixes.contains(&x[x.len() - 1]) => x,
                _ => vec![p.to_vec()],
            });
        }
        (out.len() > 1 || out[0].len() > 1).then_some(out)
    }
}
