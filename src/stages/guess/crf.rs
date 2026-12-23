//! The joint stress-and-phone CRF and its exact decoder. A reading of word w is the stressed letter q and a label y_i
//! per letter, with the score
//! S(q, y) = σ(w, q) + Σ_i u(w, i, q, y_i) + Σ_i e(y_{i-1}, y_i, w_i) and p(q, y | w) = exp S(q, y) / Z.
//! Given q it is a linear-chain CRF, so one forward and Viterbi pass (a chain) per candidate q is exact. The label of
//! the stressed letter must hold a vowel phone.
//! - Label: the phones one letter reads as, possibly none. Label 0 is the most frequent one and has no weights.
//! - Candidate q: a letter of a vowel group that may carry the stress.
//! - Key: a named property of the spelling (features.rs Head), its head and its parts (WINDOW a_b). Only q keys read q.
//! - Row: the weights of one key for all labels of one letter.

use crate::dist::{argmax, logaddexp};
use crate::model::load::{bounded, refuse};
use crate::stages::guess::features::{self, KeyCode, KeySymbols, KeyTable, Spelling, Syllables, name_code};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use std::hash::{BuildHasherDefault, Hasher};

/// A map from key code. FxHash hashes a u128 in 32-bit steps on wasm32 and its values cluster. This hash folds the code
/// to 64 bits and mixes it on every target.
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
    pub(crate) labels: Vec<Vec<Box<str>>>,
    /// Whether each label holds a vowel phone.
    is_vowel: Vec<bool>,
    /// Key code (features::KeyCode) to its row, a range of w.
    rows: KeyMap<(usize, usize)>,
    /// The rows, each the (label, weight) pairs the model file lists for it.
    w: Vec<(usize, f64)>,
}

/// The transition weights e(a, b, c) for one (previous letter, letter c), as a matrix over (label a, label b).
struct Transition {
    /// The weights, row-major over (a, b). Column 0 (the first label of c) is always 0.
    score: Vec<f64>,
    /// exp(score - max), the transition factors of the scaled forward pass.
    exp_score: Vec<f64>,
    /// The largest weight of the matrix.
    max: f64,
}

/// The model: the letter weights u by the letter and q keys, the transition weights e, the stress weights σ by the
/// stress keys, and the spelling facts the keys read.
pub struct Crf {
    /// The letters of the alphabet, numbered by index.
    pub(crate) letters: Vec<Letter>,
    /// Letter to its number. The keys of this map are the alphabet.
    pub(crate) index: FxHashMap<char, usize>,
    /// Transition matrices, at previous letter * letters.len() + letter.
    transitions: Vec<Transition>,
    /// Stress key code to (stored order, weight). The stored order fixes the order of summation.
    stress: KeyMap<(usize, f64)>,
    symbols: KeySymbols,
    pub(crate) spelling: Spelling,
}

/// A letter of the model file: its labels and weight rows.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LetterFile {
    /// The labels this letter may take, each its phones joined by dots, "" for silent. The first has no weights.
    labels: Vec<String>,
    /// Key name to {label: weight}. A label without an entry has weight 0 in that row.
    rows: FxHashMap<String, FxHashMap<String, f64>>,
}

/// The most labels of all letters together. The transitions of 2,048 labels take 64 MiB.
const LABELS: usize = 2048;

/// The code of the key k of a letter row or a stress weight (features.rs name_code).
fn key_code(symbols: &KeySymbols, k: &str) -> Result<u128, String> {
    name_code(symbols, k).ok_or_else(|| {
        format!("model key {k}: an unknown head, a character above U+FFFF or past the 106 symbols, or too long")
    })
}

/// A labelling of a word by the CRF: the stressed letter (None without a vowel letter), log p(q, y | w) and the labels.
#[derive(Clone)]
pub struct Labels<'a> {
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

impl Crf {
    /// The CRF of the model file (load.rs File), with the spelling section. Letter weights become one row of (label,
    /// weight) pairs per key code, transition weights one dense matrix per (previous letter, letter).
    pub(crate) fn new(
        letters: FxHashMap<char, LetterFile>,
        transition_rows: Vec<(String, String, char, f64)>,
        stress_weights: Vec<(String, f64)>,
        spelling: Spelling,
    ) -> Result<Crf, String> {
        let (names, files): (Vec<char>, Vec<LetterFile>) = letters.into_iter().unzip();
        let index: FxHashMap<char, usize> = names.iter().enumerate().map(|(i, &c)| (c, i)).collect();
        let mut symbols = KeySymbols::default();
        files
            .iter()
            .flat_map(|l| l.rows.keys())
            .chain(stress_weights.iter().map(|x| &x.0))
            .for_each(|k| symbols.add(k));
        let (mut letters, mut raw) = (vec![], vec![]);
        for (c, l) in names.iter().zip(files) {
            // The CRF takes the first label of a letter where no weight speaks for another one.
            refuse(l.labels.is_empty(), || format!("model letter {c}: no labels"))?;
            l.labels.iter().try_for_each(|x| bounded(x, &format!("letter {c} label")))?;
            let (mut rows, mut w) = (KeyMap::default(), vec![]);
            for (k, r) in &l.rows {
                let from = w.len();
                for (a, &v) in r {
                    let bad = || format!("model letter {c} key {k}: {a:?} is not one of its labels");
                    w.push((l.labels.iter().position(|x| x == a).ok_or_else(bad)?, v));
                }
                rows.insert(key_code(&symbols, k)?, (from, w.len()));
            }
            let labels: Vec<Vec<Box<str>>> =
                l.labels.iter().map(|x| x.split_terminator('.').map(Box::from).collect()).collect();
            let is_vowel = labels.iter().map(|y| y.iter().any(|p| spelling.vowel(p))).collect();
            letters.push(Letter { labels, is_vowel, rows, w });
            raw.push(l.labels);
        }
        if let Some(c) = names
            .iter()
            .zip(&letters)
            .find(|(c, l)| spelling.vowel_letters.contains(c) && !l.is_vowel.contains(&true))
            .map(|(c, _)| c)
        {
            return Err(format!("model letter {c}: a vowel letter needs a label with a vowel phone"));
        }
        if raw.iter().map(Vec::len).sum::<usize>() > LABELS {
            return Err(format!("model letters: over {LABELS} labels in all"));
        }
        let weights: FxHashMap<(&str, &str, char), f64> =
            transition_rows.iter().map(|(a, b, c, v)| ((&a[..], &b[..], *c), *v)).collect();
        let mut transitions = vec![];
        for a in &raw {
            for (cb, b) in raw.iter().enumerate() {
                let (ka, kb) = (a.len(), b.len());
                let mut score = vec![0.0; ka * kb];
                for x in 0..ka {
                    for y in 1..kb {
                        if let Some(&v) = weights.get(&(&a[x][..], &b[y][..], names[cb])) {
                            score[x * kb + y] = v;
                        }
                    }
                }
                let max = score.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let exp_score = score.iter().map(|v| libm::exp(v - max)).collect();
                transitions.push(Transition { score, exp_score, max });
            }
        }
        let mut seen = FxHashSet::default();
        if let Some((k, _)) = stress_weights.iter().find(|(k, _)| !seen.insert(k.as_str())) {
            return Err(format!("model stress_weights key {k}: twice"));
        }
        let stress = stress_weights
            .iter()
            .enumerate()
            .map(|(i, (k, v))| Ok((key_code(&symbols, k)?, (i, *v))))
            .collect::<Result<_, String>>()?;
        Ok(Crf { letters, index, transitions, stress, symbols, spelling })
    }

    /// Whether every letter of w is a letter of the alphabet, so the CRF can read w.
    pub fn in_alphabet(&self, w: &[char]) -> bool {
        w.iter().all(|c| self.index.contains_key(c))
    }

    /// Add to scores (one per label) the row of key k, if the letter has it.
    fn add_row(l: &Letter, scores: &mut [f64], k: KeyCode) {
        if let Some(&(a, b)) = k.code().and_then(|c| l.rows.get(&c)) {
            for &(k, v) in &l.w[a..b] {
                scores[k] += v;
            }
        }
    }

    /// σ(w, q) for every candidate q. The weights are summed in stored order, whatever the order of the keys.
    fn stress_scores(&self, w: &[char], syl: &Syllables, table: &KeyTable<u8>) -> Vec<(Option<usize>, f64)> {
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

    /// One chain: the forward and the Viterbi pass over node scores nodes (states of position p at `off[p]..off[p +
    /// 1]`). Returns the best path score, log Z and the best path. The forward messages are scaled to sum 1, so none
    /// overflows.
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
                // Written twice, so that the loop without the forward sum (best_labels) has no test per cell.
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
        let mut k = argmax(&t.best);
        let top = t.best[k];
        let mut path = vec![k; ids.len()];
        for p in (1..ids.len()).rev() {
            k = t.back[off[p] + k];
            path[p - 1] = k;
        }
        (top, log_z, path)
    }

    /// The n best label paths of one chain over nodes (as in forward_viterbi), best first, each with its score. The
    /// table holds (score, previous state, rank of the previous path) at `(state * n) + rank`, kept the number per
    /// state. On a tie the path found first comes first.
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
                // Each list of a state is sorted, so its first entry that does not beat the n-th kept ends it.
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

    /// The most probable reading of w: the q with the largest σ(w, q) + V_q, V_q the Viterbi score given q. Its log
    /// probability is that sum less log Z. Ranking by the sum keeps the rounding of log Z from breaking ties. The last
    /// candidate wins a tie.
    pub fn best(&self, w: &[char]) -> Labels<'_> {
        self.decode(w, 1, true).swap_remove(0)
    }

    /// best without the forward pass: the same stress and labels, and a log probability that is not a number.
    pub fn best_labels(&self, w: &[char]) -> Labels<'_> {
        self.decode(w, 1, false).swap_remove(0)
    }

    /// The n most probable readings of w, best first, each with log p(q, y | w). The first is that of best. Two
    /// readings can have the same phones (Language::crf_spread adds them up).
    pub fn kbest(&self, w: &[char], n: usize) -> Vec<Labels<'_>> {
        self.decode(w, n, true)
    }

    /// kbest, with log Z and so the log probabilities only if with_z.
    fn decode(&self, w: &[char], n: usize, with_z: bool) -> Vec<Labels<'_>> {
        let ids: Vec<usize> = w.iter().map(|c| self.index[c]).collect();
        let syl = features::syllables(w, &self.spelling);
        let table = KeyTable::new(&syl, |c| self.symbols.code(c));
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
            let labels = ids.iter().zip(&path).map(|(&l, &k)| &self.letters[l].labels[k][..]).collect();
            Labels { stress, log_prob: score - log_z, labels }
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
        // A chain whose Viterbi path is below the n-th best Viterbi path of all chains adds nothing to the n best.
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
                // kbest_chain adds in another order than forward_viterbi, so a tied path can come out a rounding step
                // higher. Capping at v keeps kbest(w, n)[0] equal to best(w).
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
