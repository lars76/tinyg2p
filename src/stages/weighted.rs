//! A softmax over weighted features: the reading of a heteronym by the words around it (heteronym.rs) and the decisions
//! inside a run (decide/mod.rs). A model has templates, and headers with the weights of their features:
//! - A template [letter, atoms, n] gives a feature: the letter, then the values of the atoms joined by spaces, or none
//!   if a value is absent. An atom [kind, a, b] is a value at offset a from the target, and b bounds it (Place::value).
//!   With n over 1 the template gives a feature at each of n offsets, from a on away from the target and up to the last
//!   unit or word, and equal features count once.
//! - A header # key, labels, biases, scale, min_p stands before its rows, each a feature with 8-bit weights. Biases and
//!   weights are those of the labels after the first, which scores 0. Any other label scores its bias plus scale times
//!   the sum of its weights of the features that are there.

use crate::model::load::{TableRow, finite, refuse};
use crate::stages::scan::LONG;
use rustc_hash::FxHashMap;

/// The largest number of a header, so that no score overflows.
const LARGEST: f64 = 1e6;

pub(crate) type Atom<A> = (A, i32, i32);
pub(crate) type Template<A> = (char, Vec<Atom<A>>, u32);

/// The surroundings of a target.
pub(crate) trait Place<A> {
    /// Push the value of an atom onto v. False if absent.
    fn value(&self, atom: Atom<A>, v: &mut String) -> bool;
    /// The number of units or words on one side of the target.
    fn side(&self, left: bool) -> usize;
}

pub(crate) struct Header<L> {
    pub(crate) labels: Vec<L>,
    bias: Vec<f64>,
    pub(crate) scale: f64,
    pub(crate) min_p: f64,
    /// Feature to the offset of its weights.
    rows: FxHashMap<Box<str>, u32>,
    /// The letters of the features, a bit each (letter_bit).
    letters: u128,
}

/// The bit of the letter of a feature. Letters beyond ASCII can share one.
fn letter_bit(c: char) -> u128 {
    1 << (c as u32 % 128)
}

pub(crate) struct Weighted<A, L> {
    pub(crate) templates: Vec<Template<A>>,
    pub(crate) heads: Vec<Header<L>>,
    /// Key to its headers.
    pub(crate) by_key: FxHashMap<Box<str>, Vec<u32>>,
    weights: Vec<i8>,
}

impl<A: Copy, L> Weighted<A, L> {
    /// The model of lines, headers and their features, their weights cut off the front of w. label reads a label of a key.
    pub(crate) fn new(
        templates: Vec<Template<A>>,
        lines: Vec<TableRow<0>>,
        w: &mut &[u8],
        label: impl Fn(&str, &str) -> Option<L>,
    ) -> Result<Self, String> {
        for (l, atoms, n) in &templates {
            // Numbers beyond a piece of a run mean nothing.
            let far = |x: &Atom<A>| x.1.unsigned_abs() as usize > LONG || !(0..=LONG as i32).contains(&x.2);
            refuse(atoms.iter().any(far) || !(1..=LONG as u32).contains(n), || {
                format!("model template {l}: a number below 0 or beyond {LONG}")
            })?;
        }
        let mut m = Weighted { templates, heads: vec![], by_key: FxHashMap::default(), weights: vec![] };
        for (line, []) in lines {
            let bad = || format!("model block line {line:?}");
            if let Some(h) = line.strip_prefix('#') {
                let [key, labels, bias, scale, min_p] = h.split('\t').collect::<Vec<_>>()[..] else {
                    return Err(bad());
                };
                let labels: Vec<L> = labels.split(' ').map(|x| label(key, x)).collect::<Option<_>>().ok_or_else(bad)?;
                let number = |x| finite(x).filter(|x| x.abs() <= LARGEST);
                let bias: Vec<f64> = bias.split_terminator(' ').map(number).collect::<Option<_>>().ok_or_else(bad)?;
                refuse(bias.len() + 1 != labels.len(), bad)?;
                let (scale, min_p) = number(scale).zip(number(min_p)).ok_or_else(bad)?;
                m.by_key.entry(key.into()).or_default().push(m.heads.len() as u32);
                m.heads.push(Header { labels, bias, scale, min_p, rows: FxHashMap::default(), letters: 0 });
            } else {
                let h = m.heads.last_mut().ok_or_else(bad)?;
                h.letters |= line.chars().next().map_or(0, letter_bit);
                let row = w.split_off(..h.bias.len()).ok_or("model block weights: truncated")?;
                refuse(h.rows.insert(line.clone(), m.weights.len() as u32).is_some(), || {
                    bad() + ": the feature twice"
                })?;
                m.weights.extend(row.iter().map(|&x| x as i8));
            }
        }
        Ok(m)
    }

    /// The scores of the labels at a place, by the biases and weights of all of heads, which have as many labels and one
    /// scale.
    pub(crate) fn score(&self, heads: &[&Header<L>], place: &impl Place<A>) -> Vec<f64> {
        let mut z = vec![0.0; heads[0].labels.len()];
        let (mut key, mut found) = (String::with_capacity(64), vec![]);
        let letters = heads.iter().fold(0, |x, h| x | h.letters);
        for (letter, atoms, n) in self.templates.iter().filter(|t| letters & letter_bit(t.0) != 0) {
            for i in 0..*n as i32 {
                let on = |a: i32| a + i * a.signum();
                if *n > 1 && atoms.iter().any(|x| on(x.1).unsigned_abs() as usize > place.side(x.1 < 0)) {
                    break;
                }
                key.clear();
                key.push(*letter);
                let whole = atoms.iter().enumerate().all(|(k, &(kind, a, b))| {
                    key.push_str(if k > 0 { " " } else { "" });
                    place.value((kind, on(a), b), &mut key)
                });
                for h in heads.iter().filter(|_| whole) {
                    let Some(&row) = h.rows.get(&*key).filter(|row| !found.contains(*row)) else { continue };
                    found.push(row);
                    z[1..].iter_mut().zip(&self.weights[row as usize..]).for_each(|(z, &w)| *z += f64::from(w));
                }
            }
        }
        z.iter_mut().for_each(|z| *z *= heads[0].scale);
        heads.iter().for_each(|h| z[1..].iter_mut().zip(&h.bias).for_each(|(z, b)| *z += b));
        z
    }
}
