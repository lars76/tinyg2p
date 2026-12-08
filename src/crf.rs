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

use crate::features::{self, KeyCode, Spelling, Syllables, Symbols, Table};
use rustc_hash::FxHashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A map from key code. FxHash on a 32-bit target (wasm32) hashes a u128 key code in 32-bit steps that cluster, which
/// made reading a word ten times slower there. This hash folds the code to 64 bits and mixes it on every target.
pub type KeyMap<V> = std::collections::HashMap<u128, V, BuildHasherDefault<KeyHash>>;

#[derive(Default)]
pub struct KeyHash(u64);

impl Hasher for KeyHash {
    fn write(&mut self, _: &[u8]) {
        unreachable!("KeyMap hashes only u128 key codes")
    }

    fn write_u128(&mut self, x: u128) {
        let h = (x as u64 ^ ((x >> 64) as u64).rotate_left(29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = h ^ h >> 32;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// The weights of one letter.
pub struct Letter {
    /// Its labels, each a list of phones.
    pub labels: Vec<Vec<Box<str>>>,
    /// Whether each label holds a vowel phone.
    pub is_vowel: Vec<bool>,
    /// Key code (features::KeyCode) to its row, a range of w.
    pub rows: KeyMap<(usize, usize)>,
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
    pub stress: KeyMap<(usize, f64)>,
    pub symbols: Symbols,
    pub spelling: Spelling,
}

/// A reading of a word: the stressed letter (None without a vowel letter), log p(q, y | w) and the labels.
#[derive(Clone)]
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
    if t > 0.0 { x + libm::log1p(libm::exp(-t)) } else { y + libm::log1p(libm::exp(t)) }
}

impl Crf {
    /// Add to scores (one per label) the row of key k, if the letter has it.
    fn add_row(l: &Letter, scores: &mut [f64], k: KeyCode) {
        if let Some(&(a, b)) = k.code().and_then(|c| l.rows.get(&c)) {
            for &(k, v) in &l.w[a..b] {
                scores[k] += v;
            }
        }
    }

    /// σ(w, q) for every candidate q, the sum of its stress key weights. The hit weights are summed in
    /// stored order, so the sum does not depend on the order in which keys are emitted.
    fn stress_scores(&self, w: &[char], syl: &Syllables, table: &Table<u8>) -> Vec<(Option<usize>, f64)> {
        let mut hit: Vec<(usize, f64)> = vec![];
        features::candidates(&syl.groups, self.spelling.stress)
            .iter()
            .map(|&(q, gi)| {
                hit.clear();
                features::stress_keys(w, syl, table, q, gi, &self.spelling, &mut |k: KeyCode| {
                    hit.extend(k.code().and_then(|c| self.stress.get(&c)));
                });
                hit.sort_by_key(|x| x.0);
                (q, hit.iter().fold(0.0, |x, y| x + y.1))
            })
            .collect()
    }

    /// One chain: the forward pass and the Viterbi pass together over node scores nodes (states of position p at
    /// `off[p]..off[p + 1]`). Returns the best path score, log Z of the chain and the best path. The forward
    /// messages are scaled to sum 1 at each position, with the shifts kept in log_z, so they do not overflow.
    fn forward_viterbi(
        &self,
        nodes: &[f64],
        off: &[usize],
        ids: &[usize],
        t: &mut Scratch,
        with_z: bool,
    ) -> (f64, f64, Vec<usize>) {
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
            let mut shift = 0.0;
            if p > 0 {
                let (n_prev, k) = (t.best.len(), node.len());
                let tr = &self.transitions[ids[p - 1] * self.letters.len() + ids[p]];
                let from = &mut t.back[off[p]..off[p + 1]];
                t.next_best.resize(k, 0.0);
                if with_z {
                    t.next_alpha.resize(k, 0.0);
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
                } else {
                    for b in 0..k {
                        let (mut top, mut at) = (t.best[0] + tr.score[b], 0);
                        for a in 1..n_prev {
                            let v = t.best[a] + tr.score[a * k + b];
                            if v > top {
                                (top, at) = (v, a);
                            }
                        }
                        (from[b], t.next_best[b]) = (at, top + node[b]);
                    }
                }
                std::mem::swap(&mut t.best, &mut t.next_best);
                shift = tr.max;
            }
            if with_z {
                let m = node.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                for (x, y) in t.alpha.iter_mut().zip(node) {
                    *x *= libm::exp(y - m);
                }
                let total = t.alpha.iter().sum::<f64>();
                for x in t.alpha.iter_mut() {
                    *x /= total;
                }
                log_z = log_z + libm::log(total) + m + shift;
            }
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

    /// The n best label paths of one chain over node scores nodes (laid out as in forward_viterbi), best first, each
    /// with its score. Viterbi that keeps the n best partial paths per state, each as (score, previous state, rank of
    /// the previous path) at `(state * n) + rank` of one table, with the number kept per state in kept. On a tie the
    /// path found first comes first, as in forward_viterbi.
    fn kbest_chain(&self, nodes: &[f64], off: &[usize], ids: &[usize], n: usize) -> Vec<(f64, Vec<usize>)> {
        let states = off[ids.len()];
        let mut table = vec![(0.0, 0, 0); states * n];
        let mut kept = vec![0; states];
        for (b, &v) in nodes[..off[1]].iter().enumerate() {
            if v.is_finite() {
                (table[b * n], kept[b]) = ((v, 0, 0), 1);
            }
        }
        let mut c: Vec<(f64, usize, usize)> = vec![];
        for p in 1..ids.len() {
            let (k, tr) = (off[p + 1] - off[p], &self.transitions[ids[p - 1] * self.letters.len() + ids[p]]);
            for b in 0..k {
                let (to, v) = (off[p] + b, nodes[off[p] + b]);
                if !v.is_finite() {
                    continue;
                }
                c.clear();
                // The n best in the order a stable sort gives: each list of a state is sorted, so its first entry
                // that does not beat the n-th kept ends it.
                for a in 0..off[p] - off[p - 1] {
                    let from = off[p - 1] + a;
                    let edge = tr.score[a * k + b] + v;
                    for r in 0..kept[from] {
                        let x = table[from * n + r].0 + edge;
                        if c.len() == n && x.total_cmp(&c[n - 1].0).is_le() {
                            break;
                        }
                        let at = c.partition_point(|y| y.0.total_cmp(&x).is_ge());
                        if c.len() == n {
                            c.pop();
                        }
                        c.insert(at, (x, from, r));
                    }
                }
                table[to * n..to * n + c.len()].copy_from_slice(&c);
                kept[to] = c.len();
            }
        }
        let last = off[ids.len() - 1];
        c.clear();
        c.extend((last..states).flat_map(|s| (0..kept[s]).map(move |r| (0.0, s, r))));
        c.iter_mut().for_each(|x| x.0 = table[x.1 * n + x.2].0);
        c.sort_by(|x, y| y.0.total_cmp(&x.0));
        c.truncate(n);
        c.iter()
            .map(|&(score, mut s, mut r)| {
                let mut path = vec![0; ids.len()];
                for p in (0..ids.len()).rev() {
                    path[p] = s - off[p];
                    (_, s, r) = table[s * n + r];
                }
                (score, path)
            })
            .collect()
    }

    /// The most probable reading of w: the candidate q with the largest σ(w, q) + V_q, V_q the score of the Viterbi
    /// labels given q. Its log probability log p(q, y | w) = σ(w, q) + V_q - log Z, with Z = Σ_q exp σ Z_q and Z_q the
    /// partition function of the chain given q, which the segmenter gate compares with ln gate. Ranking by the raw sum
    /// keeps log Z_q, which cancels in exact arithmetic, from breaking ties by rounding. On a tie the last candidate
    /// wins.
    pub fn best(&self, w: &[char]) -> Reading<'_> {
        self.decode(w, 1, true).swap_remove(0)
    }

    /// best without the forward pass: the same stress and labels, and a log probability that is not a number.
    pub fn best_labels(&self, w: &[char]) -> Reading<'_> {
        self.decode(w, 1, false).swap_remove(0)
    }

    /// The n most probable readings of w (letters of the alphabet) over all candidates, best first, each with
    /// log p(q, y | w). The first is the reading best gives, with the same log probability: each chain leads with its
    /// Viterbi path, and the paths are ranked by the raw sum σ(w, q) + V, the later candidate first on a tie. Two
    /// readings can have the same phones (Language::crf_spread adds them up).
    pub fn kbest(&self, w: &[char], n: usize) -> Vec<Reading<'_>> {
        self.decode(w, n, true)
    }

    /// kbest, with log Z and so the log probabilities only if with_z.
    fn decode(&self, w: &[char], n: usize, with_z: bool) -> Vec<Reading<'_>> {
        let ids: Vec<usize> = w.iter().map(|c| self.index[c]).collect();
        let syl = features::syllables(w, &self.spelling);
        let table = Table::new(&syl, |c| self.symbols.code(c));
        let cands = self.stress_scores(w, &syl, &table);
        let mut off = Vec::with_capacity(w.len() + 1);
        off.push(0);
        for &l in &ids {
            off.push(off.last().unwrap() + self.letters[l].labels.len());
        }
        // The letter keys do not read q, so they are scored once and copied into each chain.
        let mut base = vec![0.0; off[w.len()]];
        for i in 0..w.len() {
            let (l, r) = (&self.letters[ids[i]], &mut base[off[i]..off[i + 1]]);
            features::letter_keys(w, i, &self.spelling, &syl, &table, &mut |k| Self::add_row(l, r, k));
        }
        let (mut nodes, mut t) = (vec![0.0; base.len()], Scratch::default());
        // The node scores of every chain, one after the other, for kbest_chain.
        let mut kept: Vec<f64> = vec![];
        let chains: Vec<_> = cands
            .into_iter()
            .map(|(q, s)| {
                nodes.copy_from_slice(&base);
                for i in 0..w.len() {
                    let r = &mut nodes[off[i]..off[i + 1]];
                    let l = &self.letters[ids[i]];
                    features::q_keys(w, i, q, &self.spelling, &syl, &table, &mut |k| Self::add_row(l, r, k));
                    if q == Some(i) {
                        for (x, &v) in r.iter_mut().zip(&self.letters[ids[i]].is_vowel) {
                            if !v {
                                *x = f64::NEG_INFINITY;
                            }
                        }
                    }
                }
                let (v, log_z, path) = self.forward_viterbi(&nodes, &off, &ids, &mut t, with_z);
                if n > 1 {
                    kept.extend_from_slice(&nodes);
                }
                (q, s, log_z, v, path)
            })
            .collect();
        let log_z = if with_z { chains.iter().map(|c| c.1 + c.2).reduce(logaddexp).unwrap() } else { f64::NAN };
        let reading = |(stress, score, path): (Option<usize>, f64, Vec<usize>)| {
            let labels = w.iter().zip(&path).map(|(c, &k)| &self.letters[self.index[c]].labels[k][..]).collect();
            Reading { stress, log_prob: score - log_z, labels }
        };
        if n == 1 {
            // One pass, the later candidate on a tie, as the stable sort of the reversed chains gives below.
            let top = chains
                .into_iter()
                .map(|(q, s, _, v, path)| (q, s + v, path))
                .reduce(|b, r| if r.1.total_cmp(&b.1).is_ge() { r } else { b })
                .unwrap();
            return vec![reading(top)];
        }
        // Every other path of a chain scores at most its Viterbi path, so a chain whose Viterbi path is below the
        // n-th best Viterbi path of all chains adds nothing to the n best.
        let mut tops: Vec<f64> = chains.iter().map(|c| c.1 + c.3).collect();
        tops.sort_by(|a, b| b.total_cmp(a));
        let floor = if tops.len() >= n { tops[n - 1] } else { f64::NEG_INFINITY };
        let more: Vec<Vec<(f64, Vec<usize>)>> = chains
            .iter()
            .zip(kept.chunks(base.len()))
            .map(|((_, s, _, v, path), nodes)| {
                if s + v < floor {
                    return vec![];
                }
                // kbest_chain adds in another order than forward_viterbi, so a path that ties the Viterbi path
                // can come out a rounding step above it. Capping at v keeps the Viterbi path first, so
                // kbest(w, n)[0] is best(w).
                let mut more = self.kbest_chain(nodes, &off, &ids, n);
                more.retain(|x| x.1 != *path);
                more.truncate(n - 1);
                more.iter_mut().for_each(|x| x.0 = x.0.min(*v));
                more
            })
            .collect();
        let mut all: Vec<(Option<usize>, f64, Vec<usize>)> = chains
            .into_iter()
            .zip(more)
            .rev()
            .flat_map(|((q, s, _, v, path), more)| {
                std::iter::once((v, path)).chain(more).map(move |(v, path)| (q, s + v, path))
            })
            .collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        all.truncate(n);
        all.into_iter().map(reading).collect()
    }
}
