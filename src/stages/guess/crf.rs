//! The joint stress-and-phone CRF and its exact decoder. A reading of word w is the stressed letter q and a label y_i
//! per letter, with the score
//! S(q, y) = σ(w, q) + Σ_i u(w, i, q, y_i) + Σ_i e(y_{i-1}, y_i, w_i) and p(q, y | w) = exp S(q, y) / Z.
//! Given q it is a linear-chain CRF, so one forward and Viterbi pass (a chain) per candidate q is exact. The label of
//! the stressed letter must hold a vowel phone.
//! - Label: the phones one letter reads as, possibly none. Label 0 is the most frequent one and has no weights.
//! - Candidate q: a letter of a vowel group that may carry the stress.
//! - Key: a named property of the spelling (features.rs Head), its head and its parts (WINDOW a_b). Only q keys read q.
//! - Row: the weights of one key for all labels of one letter.

use crate::dist::logaddexp;
use crate::model::load::{PHONES, Part, Parts, bounded, finite, refuse};
use crate::stages::guess::features::{self, KeyCode, KeySymbols, KeyTable, Spelling, Syllables, name_code};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use std::hash::{BuildHasherDefault, Hasher};

/// A map from key code. FxHash hashes a u128 in 32-bit steps on wasm32 and its values cluster. This hash folds the code
/// to 64 bits and mixes it on every target.
type KeyMap = std::collections::HashMap<Code, u32, BuildHasherDefault<KeyHash>>;

/// A key code at the alignment of u32, so that an entry of a KeyMap takes 20 bytes in place of 32.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[repr(Rust, packed(4))]
struct Code(u128);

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
    /// Key code (features::KeyCode) to its row r, the range from ends[r] to ends[r + 1] of w. Row 0 is empty.
    rows: KeyMap,
    ends: Vec<u32>,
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
    /// Stress key code to the place of its weight. The weights are in stored order, which fixes the order of summation,
    /// after a 0 for the keys without one.
    stress: KeyMap,
    stress_weights: Vec<f64>,
    symbols: KeySymbols,
    pub(crate) spelling: Spelling,
}

/// The CRF of the model file. Its weights are tables (load.rs Parts::table).
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct CrfFile {
    /// Per letter the labels it may take, each its phones joined by dots, "" for silent. The first has no weights.
    pub(crate) letters: FxHashMap<char, Vec<String>>,
    /// The letter weights: the letter and key name, then the numbers of the labels with a weight and their weights, both
    /// joined by spaces.
    rows: Part,
    /// The transition weights: "c TAB b TAB a", then the weight for label a on the previous letter followed by label b
    /// on letter c. The first label of c has none.
    transitions: Part,
    /// The stress weights: key name, weight. Their order is that of the summation.
    stress: Part,
}

/// The most labels of all letters together. The transitions of 2,048 labels take 64 MiB.
const LABELS: usize = 2048;

/// The largest weight, so that no score overflows and ROUNDING holds.
const WEIGHT: f64 = 1e4;

/// More than two sums of the same scores in another order can differ by.
const ROUNDING: f64 = 1e-6;

/// The weight that the text x writes.
fn weight(x: &str) -> Result<f64, String> {
    finite(x).filter(|v| v.abs() <= WEIGHT).ok_or_else(|| format!("model weight {x:?}: no number up to {WEIGHT}"))
}

/// The code of the key k of a letter row or a stress weight (features.rs name_code).
fn key_code(symbols: &mut KeySymbols, k: &str) -> Result<u128, String> {
    name_code(symbols, k).ok_or_else(|| {
        format!("model key {k}: an unknown head, a character above U+FFFF or past the 106 symbols, or too long")
    })
}

/// Give m the value 0 at every key that is narrower than one of its keys (features.rs narrower), so the key functions
/// can stop where m has no key.
fn add_narrower(symbols: &KeySymbols, m: &mut KeyMap) {
    let mut todo: Vec<Code> = m.keys().copied().collect();
    while let Some(c) = todo.pop() {
        for k in features::narrower(symbols, c.0).into_iter().flatten().map(Code) {
            m.entry(k).or_insert_with(|| {
                todo.push(k);
                0
            });
        }
    }
}

/// A labelling of a word by the CRF: the stressed letter (None without a vowel letter), log p(q, y | w) and the labels.
#[derive(Clone)]
pub struct Labels<'a> {
    pub stress: Option<usize>,
    pub log_prob: f64,
    pub labels: Vec<&'a [Box<str>]>,
}

/// A chain over a word. Label b of letter p is the state off[p] + b, and the tables hold a value per state.
struct Chain {
    /// The number of each letter of the word.
    ids: Vec<usize>,
    off: Vec<usize>,
    /// The scores u.
    nodes: Vec<f64>,
    /// The score of the best path that ends in the state.
    best: Vec<f64>,
    /// The forward messages, scaled to sum 1 per letter, so none overflows.
    alpha: Vec<f64>,
    /// The paths to each state found so far (Crf::ranked), at state * n + rank, and how many.
    ranks: Vec<(f64, usize, usize)>,
    found: Vec<usize>,
}

/// A path found: its score, the stressed letter and a label per letter.
type Path = (f64, Option<usize>, Vec<usize>);

impl Crf {
    /// The CRF of the model file with the spelling section. Letter weights become one row of (label, weight) pairs per
    /// key code, transition weights one dense matrix per (previous letter, letter).
    pub(crate) fn new(f: CrfFile, parts: Parts, spelling: Spelling) -> Result<Crf, String> {
        let (names, raw): (Vec<char>, Vec<Vec<String>>) = f.letters.into_iter().unzip();
        let index: FxHashMap<char, usize> = names.iter().enumerate().map(|(i, &c)| (c, i)).collect();
        let (mut letters, mut symbols) = (vec![], KeySymbols::default());
        for (c, l) in names.iter().zip(&raw) {
            // The CRF takes the first label of a letter where no weight speaks for another one.
            refuse(l.is_empty(), || format!("model letter {c}: no labels"))?;
            l.iter().try_for_each(|x| bounded(x, &format!("letter {c} label")))?;
            let labels: Vec<Vec<Box<str>>> =
                l.iter().map(|x| x.split_terminator('.').map(Box::from).collect()).collect();
            let is_vowel = labels.iter().map(|y| y.iter().any(|p| spelling.vowel(p))).collect();
            letters.push(Letter { labels, is_vowel, rows: KeyMap::default(), ends: vec![0, 0], w: vec![] });
        }
        for (key, [labels, weights]) in parts.table(f.rows, "crf rows", PHONES)? {
            let bad = || format!("model crf row {key:?}: no letter of the model, or labels {labels:?} without weights");
            let mut cs = key.chars();
            let l = cs.next().and_then(|c| index.get(&c)).map(|&i| &mut letters[i]).ok_or_else(bad)?;
            let mut weights = weights.split(' ');
            for a in labels.split(' ') {
                let a = a.parse().ok().filter(|&a| a < l.labels.len()).ok_or_else(bad)?;
                l.w.push((a, weight(weights.next().ok_or_else(bad)?)?));
            }
            refuse(weights.next().is_some(), bad)?;
            let twice = l.rows.insert(Code(key_code(&mut symbols, cs.as_str())?), l.ends.len() as u32 - 1).is_some();
            refuse(twice, || format!("model crf row {key:?}: twice"))?;
            l.ends.push(l.w.len() as u32);
        }
        letters.iter_mut().for_each(|l| add_narrower(&symbols, &mut l.rows));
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
        let table = parts.table(f.transitions, "crf transitions", PHONES)?;
        let mut weights: FxHashMap<(&str, &str, Option<char>), f64> = FxHashMap::default();
        for (key, [w]) in &table {
            let mut x = key.splitn(3, '\t');
            let (c, b, a) = (x.next().and_then(|c| c.parse().ok()), x.next(), x.next());
            let (a, b) = a.zip(b).ok_or_else(|| format!("model crf transition {key:?}: no letter and two labels"))?;
            weights.insert((a, b, c), weight(w)?);
        }
        let mut transitions = vec![];
        for a in &raw {
            for (cb, b) in raw.iter().enumerate() {
                let (ka, kb) = (a.len(), b.len());
                let mut score = vec![0.0; ka * kb];
                for x in 0..ka {
                    for y in 1..kb {
                        if let Some(&v) = weights.get(&(&a[x][..], &b[y][..], Some(names[cb]))) {
                            score[x * kb + y] = v;
                        }
                    }
                }
                let max = score.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let exp_score = score.iter().map(|v| libm::exp(v - max)).collect();
                transitions.push(Transition { score, exp_score, max });
            }
        }
        let (mut stress, mut stress_weights) = (KeyMap::default(), vec![0.0]);
        for (key, [w]) in parts.table(f.stress, "crf stress", PHONES)? {
            let twice = stress.insert(Code(key_code(&mut symbols, &key)?), stress_weights.len() as u32).is_some();
            refuse(twice, || format!("model crf stress {key}: twice"))?;
            stress_weights.push(weight(w)?);
        }
        add_narrower(&symbols, &mut stress);
        Ok(Crf { letters, index, transitions, stress, stress_weights, symbols, spelling })
    }

    /// Whether every letter of w is a letter of the alphabet, so the CRF can read w.
    pub fn in_alphabet(&self, w: &[char]) -> bool {
        w.iter().all(|c| self.index.contains_key(c))
    }

    /// Add to scores (one per label) the row of key k. Whether the letter has one.
    fn add_row(l: &Letter, scores: &mut [f64], k: KeyCode) -> bool {
        let row = k.code().and_then(|c| l.rows.get(&Code(c)));
        if let Some(&r) = row.filter(|r| **r > 0) {
            for &(k, v) in &l.w[l.ends[r as usize] as usize..l.ends[r as usize + 1] as usize] {
                scores[k] += v;
            }
        }
        row.is_some()
    }

    /// σ(w, q) for every candidate q. The weights are summed in stored order, whatever the order of the keys.
    fn stress_scores(&self, w: &[char], syl: &Syllables, table: &KeyTable<u8>) -> Vec<(Option<usize>, f64)> {
        let mut hit: Vec<u32> = vec![];
        features::candidates(&syl.groups, self.spelling.stress)
            .iter()
            .map(|&(q, gi)| {
                hit.clear();
                features::stress_keys(w, syl, table, q, gi, &self.spelling, &mut |k: KeyCode| {
                    let place = k.code().and_then(|c| self.stress.get(&Code(c)));
                    hit.extend(place);
                    place.is_some()
                });
                hit.sort_unstable();
                (q, hit.iter().fold(0.0, |x, &i| x + self.stress_weights[i as usize]))
            })
            .collect()
    }

    /// The transitions into letter p of a word with the letters ids.
    fn transition(&self, ids: &[usize], p: usize) -> &Transition {
        &self.transitions[ids[p - 1] * self.letters.len() + ids[p]]
    }

    /// The Viterbi pass over the nodes of t, and with_z the forward pass. Returns log Z, 0 without the forward pass.
    /// Both go through a transition matrix row by row, so that the compiler can add several labels at once.
    fn pass(&self, t: &mut Chain, with_z: bool) -> f64 {
        let mut log_z = 0.0;
        for p in 0..t.ids.len() {
            let (from, to) = (t.off[p], t.off[p + 1]);
            let node = &t.nodes[from..to];
            let (best_before, best) = t.best[..to].split_at_mut(from);
            let (alpha_before, alpha) = t.alpha[..to].split_at_mut(from);
            let mut shift = 0.0;
            if p == 0 {
                best.copy_from_slice(node);
                alpha.fill(1.0);
            } else {
                let (tr, before) = (self.transition(&t.ids, p), t.off[p - 1]);
                best.fill(f64::NEG_INFINITY);
                for (x, row) in best_before[before..].iter().zip(tr.score.chunks_exact(node.len())) {
                    for ((top, e), u) in best.iter_mut().zip(row).zip(node) {
                        let y = x + (e + u);
                        *top = if y > *top { y } else { *top };
                    }
                }
                if with_z {
                    alpha.fill(0.0);
                    for (x, row) in alpha_before[before..].iter().zip(tr.exp_score.chunks_exact(node.len())) {
                        alpha.iter_mut().zip(row).for_each(|(sum, e)| *sum += x * e);
                    }
                }
                shift = tr.max;
            }
            if with_z {
                let m = node.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                alpha.iter_mut().zip(node).for_each(|(x, u)| *x *= libm::exp(u - m));
                let total = alpha.iter().sum::<f64>();
                alpha.iter_mut().for_each(|x| *x /= total);
                log_z = log_z + libm::log(total) + m + shift;
            }
        }
        log_z
    }

    /// The path of rank r (0 the best) to a state of letter p: its score, the state before and the rank of the path to
    /// that one. None if there are fewer paths. The state after the last letter ends every path. The paths of a state
    /// are found one by one when asked for (Huang and Chiang 2005), so few states ever get a second one. On a tie the
    /// lower label before comes first.
    fn ranked(&self, t: &mut Chain, n: usize, p: usize, state: usize, r: usize) -> Option<(f64, usize, usize)> {
        if p == 0 {
            return Some((t.best[state], 0, 0)).filter(|x| r == 0 && x.0 > f64::NEG_INFINITY);
        }
        let (first, at) = (t.off[p - 1], t.off[p]);
        // The transitions, the labels of letter p and the score of the state. After the last letter all are 0.
        let into = (p < t.ids.len()).then(|| (&self.transition(&t.ids, p).score, t.off[p + 1] - at, t.nodes[state]));
        while t.found[state] <= r {
            let mut next = (f64::NEG_INFINITY, 0, 0);
            for from in first..at {
                let rank = t.ranks[state * n..][..t.found[state]].iter().filter(|x| x.1 == from).count();
                let best =
                    if rank == 0 { Some(t.best[from]) } else { self.ranked(t, n, p - 1, from, rank).map(|x| x.0) };
                let edge = into.map_or(0.0, |(e, labels, u)| e[(from - first) * labels + state - at] + u);
                if let Some(x) = best.filter(|x| x + edge > next.0) {
                    next = (x + edge, from, rank);
                }
            }
            if next.0 == f64::NEG_INFINITY {
                return None;
            }
            t.ranks[state * n + t.found[state]] = next;
            t.found[state] += 1;
        }
        Some(t.ranks[state * n + r])
    }

    /// Put the paths of the chain t with stress q, whose score is s, into top, the n best paths of all chains so far,
    /// best first. Of two paths with one score that of the later chain comes first.
    fn paths(&self, t: &mut Chain, (q, s): (Option<usize>, f64), n: usize, top: &mut Vec<Path>) {
        let len = t.ids.len();
        t.found.fill(0);
        let mut best = f64::INFINITY;
        for r in 0..n {
            let Some((x, mut state, mut rank)) = self.ranked(t, n, len, t.off[len], r) else { return };
            if top.len() == n && s + x < top[n - 1].0 - ROUNDING {
                return;
            }
            let mut path = vec![0; len];
            for p in (0..len).rev() {
                path[p] = state - t.off[p];
                (_, state, rank) = self.ranked(t, n, p, state, rank).expect("a path found");
            }
            // The best path is summed from the left, and no tied path may come out a rounding step above it.
            let edge = |p: usize| match p {
                0 => 0.0,
                _ => self.transition(&t.ids, p).score[path[p - 1] * (t.off[p + 1] - t.off[p]) + path[p]],
            };
            let left = |x: f64, p: usize| x + edge(p) + t.nodes[t.off[p] + path[p]];
            best = if r == 0 { (0..len).fold(0.0, left) } else { best };
            let score = s + if r == 0 { best } else { x.min(best) };
            top.insert(top.partition_point(|y| y.0 > score || y.0 == score && y.1 == q), (score, q, path));
            top.truncate(n);
        }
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
        let states = base.len() + 1;
        let (ranks, found) = (vec![(0.0, 0, 0); states * n], vec![0; states]);
        let mut t = Chain { ids, off, nodes: base.clone(), best: base.clone(), alpha: base.clone(), ranks, found };
        let (mut top, mut log_z) = (vec![], if with_z { f64::NEG_INFINITY } else { f64::NAN });
        for (q, s) in cands {
            t.nodes.copy_from_slice(&base);
            for i in 0..w.len() {
                let (l, r) = (&self.letters[t.ids[i]], &mut t.nodes[t.off[i]..t.off[i + 1]]);
                features::q_keys(w, i, q, &self.spelling, &syl, &table, &mut |k| Self::add_row(l, r, k));
                if q == Some(i) {
                    r.iter_mut().zip(&l.is_vowel).filter(|x| !x.1).for_each(|x| *x.0 = f64::NEG_INFINITY);
                }
            }
            let z = self.pass(&mut t, with_z);
            if with_z {
                log_z = logaddexp(log_z, s + z);
            }
            self.paths(&mut t, (q, s), n, &mut top);
        }
        let labels = |path: Vec<usize>| t.ids.iter().zip(path).map(|(&l, k)| &self.letters[l].labels[k][..]).collect();
        top.into_iter().map(|(x, stress, y)| Labels { stress, log_prob: x - log_z, labels: labels(y) }).collect()
    }
}
