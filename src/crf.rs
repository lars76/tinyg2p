//! The joint stress-and-phone CRF and its exact decoder.
//! A reading of word w is the stressed letter q and a label y_i per letter. Its score is
//! S(q, y) = σ(w, q) + Σ_i u(w, i, q, y_i) + Σ_i e(y_{i-1}, y_i, w_i), and p(q, y | w) = exp S(q, y) / Z with Z summed
//! over every candidate q and label sequence. Given q the model is a linear-chain CRF over the labels, so one
//! forward and Viterbi pass per candidate gives the exact best reading. The label of the stressed letter must hold
//! a vowel phone.
//!
//! Terms used in the code and the model file:
//! - Letter: a character of the model alphabet. Position i: a place in the word, w_i the letter there.
//! - Label: the phones one position reads as, possibly none, from the label list of its letter. Label 0 is the
//!   most frequent label of its letter and has no weights.
//! - Candidate q: a letter of a vowel group that may carry the stress. Chain: the labels of a word given one q.
//! - Key: a named property of the spelling, its head (the first word) and its parts (WINDOW a_b). Letter keys and q
//!   keys are at a position, and only q keys read q. Stress keys belong to a candidate. Key code: its u128 form.
//! - Weight: one parameter of (letter, key, label), (previous label, label, letter) or a stress key. A row is the
//!   letter weights of one key for all labels of one letter.

use crate::features::{self, Sink, Spelling, Syllables, Symbols};
use rustc_hash::FxHashMap;

type Chain = (Option<usize>, f64, f64, Vec<usize>);

/// The weights of one letter.
pub struct Letter {
    /// Its labels, each a list of phones.
    pub labels: Vec<Vec<Box<str>>>,
    /// Whether each label holds a vowel phone.
    pub is_vowel: Vec<bool>,
    /// Key code (features::key_code) to its row, a range of w.
    pub rows: FxHashMap<u128, (usize, usize)>,
    /// The rows, each the (label, weight) pairs the model file lists for it.
    pub w: Vec<(usize, f64)>,
}

/// The transition weights e(a, b, c) for one (previous letter, letter c), as a matrix over (label a, label b).
pub struct Transition {
    /// The weights, row-major over (a, b). Column 0 (the first label of c) is always 0.
    pub score: Vec<f64>,
    /// exp(score - max), the transition factors of the scaled forward pass.
    pub exp_score: Vec<f64>,
    /// The largest weight of the matrix.
    pub max: f64,
}

/// The model: letter weights u, transition weights e and stress weights σ, plus the spelling facts the keys read.
/// σ(w, q) sums the weights of the stress keys of q. u(w, i, q, y_i) sums the weights of the letter keys and q keys
/// at i for label y_i.
pub struct Crf {
    /// The letters of the alphabet, numbered by index.
    pub letters: Vec<Letter>,
    /// Letter to its number. The keys of this map are the alphabet.
    pub index: FxHashMap<char, usize>,
    /// Transition matrices, at previous letter * letters.len() + letter.
    pub transitions: Vec<Transition>,
    /// Stress key code to (stored order, weight). The stored order fixes the order of summation.
    pub stress: FxHashMap<u128, (usize, f64)>,
    pub symbols: Symbols,
    pub spelling: Spelling,
}

/// The best reading of a word: the stressed letter (None without a vowel letter), log p(q, y | w) and the labels.
pub struct Reading<'a> {
    pub stress: Option<usize>,
    pub log_prob: f64,
    pub labels: Vec<&'a [Box<str>]>,
}

#[derive(Default)]
pub struct Scratch {
    alpha: Vec<f64>,
    next_alpha: Vec<f64>,
    best: Vec<f64>,
    next_best: Vec<f64>,
    back: Vec<usize>,
}

fn logaddexp(x: f64, y: f64) -> f64 {
    let t = x - y;
    if t > 0.0 { x + (-t).exp().ln_1p() } else { y + t.exp().ln_1p() }
}

impl Crf {
    /// Add to scores (one per label) the row of every key that keys emits and the letter has.
    fn add_rows(&self, letter: usize, scores: &mut [f64], keys: impl FnOnce(&mut Sink)) {
        let l = &self.letters[letter];
        keys(&mut |h, p| {
            if let Some(&(a, b)) = features::key_code(&self.symbols, h, p).and_then(|c| l.rows.get(&c)) {
                for &(k, v) in &l.w[a..b] {
                    scores[k] += v;
                }
            }
        });
    }

    /// σ(w, q) for every candidate q, the sum of its stress key weights. The hit weights are summed in
    /// stored order, so the sum does not depend on the order in which keys are emitted.
    fn stress_scores(&self, w: &[char], syl: &Syllables) -> Vec<(Option<usize>, f64)> {
        let mut hit: Vec<(usize, f64)> = vec![];
        features::candidates(&syl.groups, self.spelling.stress)
            .iter()
            .map(|&(q, gi)| {
                hit.clear();
                features::stress_keys(w, syl, q, gi, &self.spelling, &mut |h, p| {
                    hit.extend(features::key_code(&self.symbols, h, p).and_then(|c| self.stress.get(&c)));
                });
                hit.sort_by_key(|x| x.0);
                (q, hit.iter().fold(0.0, |x, y| x + y.1))
            })
            .collect()
    }

    /// One chain: the forward pass and the Viterbi pass together over node scores nodes (states of position p at
    /// `off[p]..off[p + 1]`). Returns the best path score, log Z of the chain and the best path. The forward
    /// messages are scaled to sum 1 at each position, with the shifts kept in log_z, so they do not overflow.
    fn forward_viterbi(&self, nodes: &[f64], off: &[usize], ids: &[usize], t: &mut Scratch) -> (f64, f64, Vec<usize>) {
        let k0 = off[1];
        t.alpha.clear();
        t.alpha.resize(k0, 1.0);
        t.best.clear();
        t.best.extend_from_slice(&nodes[..k0]);
        t.back.clear();
        t.back.resize(off[ids.len()], 0);
        let mut log_z = 0.0;
        for p in 0..ids.len() {
            let node = &nodes[off[p]..off[p + 1]];
            let m = node.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let mut shift = 0.0;
            if p > 0 {
                let (n_prev, k) = (t.best.len(), node.len());
                let tr = &self.transitions[ids[p - 1] * self.letters.len() + ids[p]];
                let from = &mut t.back[off[p]..off[p + 1]];
                t.next_alpha.resize(k, 0.0);
                t.next_best.resize(k, 0.0);
                let column = |b: usize| {
                    let (mut sum, mut top, mut at) = (0.0, t.best[0] + tr.score[b], 0);
                    for a in 0..n_prev {
                        sum += t.alpha[a] * tr.exp_score[a * k + b];
                        if t.best[a] + tr.score[a * k + b] > top {
                            (top, at) = (t.best[a] + tr.score[a * k + b], a);
                        }
                    }
                    (sum, top, at)
                };
                for b in 0..k {
                    let (sum, top, at) = column(b);
                    (t.next_alpha[b], from[b], t.next_best[b]) = (sum, at, top + node[b]);
                }
                std::mem::swap(&mut t.alpha, &mut t.next_alpha);
                std::mem::swap(&mut t.best, &mut t.next_best);
                shift = tr.max;
            }
            for (x, y) in t.alpha.iter_mut().zip(node) {
                *x *= (y - m).exp();
            }
            let total = t.alpha.iter().sum::<f64>();
            for x in t.alpha.iter_mut() {
                *x /= total;
            }
            log_z = log_z + total.ln() + m + shift;
        }
        let mut k = (0..t.best.len()).fold(0, |k, i| if t.best[i] > t.best[k] { i } else { k });
        let top = t.best[k];
        let mut path = vec![k; ids.len()];
        for p in (1..ids.len()).rev() {
            k = t.back[off[p] + k];
            path[p - 1] = k;
        }
        (top, log_z, path)
    }

    /// Score word w (letters of the alphabet) for every stress candidate q: per candidate (q, σ(w, q), V_q, y_q), and
    /// log Z of the word. V_q is the score of the Viterbi labels y_q (label indices) given q, and Z = Σ_q exp σ Z_q
    /// with Z_q the partition function of the chain given q.
    fn chains(&self, w: &[char]) -> (Vec<Chain>, f64) {
        let ids: Vec<usize> = w.iter().map(|c| self.index[c]).collect();
        let syl = features::syllables(w, &self.spelling);
        let cands = self.stress_scores(w, &syl);
        let mut off = Vec::with_capacity(w.len() + 1);
        off.push(0);
        for &l in &ids {
            off.push(off.last().unwrap() + self.letters[l].labels.len());
        }
        // The letter keys do not read q, so they are scored once and copied into each chain.
        let mut base = vec![0.0; off[w.len()]];
        for i in 0..w.len() {
            self.add_rows(ids[i], &mut base[off[i]..off[i + 1]], |f| {
                features::letter_keys(w, i, &self.spelling, &syl, f)
            });
        }
        let (mut nodes, mut t) = (vec![0.0; base.len()], Scratch::default());
        let paths: Vec<(f64, f64, Vec<usize>)> = cands
            .iter()
            .map(|&(q, _)| {
                nodes.copy_from_slice(&base);
                for i in 0..w.len() {
                    let r = &mut nodes[off[i]..off[i + 1]];
                    self.add_rows(ids[i], r, |f| features::q_keys(w, i, q, &self.spelling, &syl, f));
                    if q == Some(i) {
                        for (x, &v) in r.iter_mut().zip(&self.letters[ids[i]].is_vowel) {
                            if !v {
                                *x = f64::NEG_INFINITY;
                            }
                        }
                    }
                }
                self.forward_viterbi(&nodes, &off, &ids, &mut t)
            })
            .collect();
        let log_z = cands.iter().zip(&paths).map(|((_, s), (_, z, _))| s + z).reduce(logaddexp).unwrap();
        (cands.into_iter().zip(paths).map(|((q, s), (v, _, path))| (q, s, v, path)).collect(), log_z)
    }

    /// The most probable reading of w: the candidate with the largest σ(w, q) + V_q. Its log probability
    /// log p(q, y | w) = σ(w, q) + V_q - log Z, which the segmenter gate compares with ln gate. Ranking by the raw sum
    /// keeps log Z_q, which cancels in exact arithmetic, from breaking ties by rounding. On a tie the last candidate
    /// wins.
    pub fn best(&self, w: &[char]) -> Reading<'_> {
        let (chains, log_z) = self.chains(w);
        let (stress, score, path) = chains
            .into_iter()
            .map(|(q, s, v, path)| (q, s + v, path))
            .reduce(|b, r| if r.1 >= b.1 { r } else { b })
            .unwrap();
        let log_prob = score - log_z;
        let labels = w.iter().zip(&path).map(|(c, &k)| &self.letters[self.index[c]].labels[k][..]).collect();
        Reading { stress, log_prob, labels }
    }
}
