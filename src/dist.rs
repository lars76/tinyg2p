//! The readings of a word with their probabilities, for Reader::read. Language::reading runs in a mode: Fast carries
//! one reading (ipa), Spread a distribution (read). The CRF and the segmenter give probabilities (Mode::crf), nearly 1
//! for a known word, a reading that no model chose has probability 1 (Mode::sure), and every other step is a function
//! pushed through the distribution (Mode::push). The first reading of a Dist is the pick, the reading of Fast, even if
//! another is more probable.

use crate::model::Language;
use crate::packed::Packed;
use crate::stages::guess::known::RIGHT;

/// ln(e^x + e^y) without overflow.
pub(crate) fn logaddexp(x: f64, y: f64) -> f64 {
    let t = x - y;
    if t > 0.0 { x + libm::log1p(libm::exp(-t)) } else { y + libm::log1p(libm::exp(t)) }
}

/// The probability of each score of z.
pub(crate) fn softmax(z: &[f64]) -> Vec<f64> {
    let all = z[1..].iter().fold(z[0], |s, &x| logaddexp(s, x));
    z.iter().map(|x| libm::exp(x - all)).collect()
}

/// The first index of the largest value of v, 0 for an empty v.
pub(crate) fn argmax(v: &[f64]) -> usize {
    (1..v.len()).fold(0, |j, i| if v[i] > v[j] { i } else { j })
}

/// How Language::reading carries a reading.
pub trait Mode {
    type R;
    /// A reading that no model chose.
    fn sure(&self, r: Packed) -> Self::R;
    /// The pick of r. Every decision of reading is taken on the pick, as Fast takes it.
    fn pick<'a>(&self, r: &'a Self::R) -> &'a Packed;
    /// The readings f gives for the readings of parts, read independently. None if f gives None for the picks.
    fn push(&self, parts: &[Self::R], f: impl Fn(&[Packed]) -> Option<Packed>) -> Option<Self::R>;
    /// The reading of w, lower-cased letters, by the CRF and the segmenter (Language::crf_read).
    fn crf(&self, lang: &Language, w: &[char]) -> Self::R;
    /// r right as often as r and a guess that is right with probability p are right together, a known word (known.rs)
    /// at least with RIGHT.
    fn guessed(&self, r: Self::R, p: f64, known: impl FnOnce() -> bool) -> Self::R;
}

/// One reading.
pub struct Fast;

impl Mode for Fast {
    type R = Packed;

    fn sure(&self, r: Packed) -> Packed {
        r
    }

    fn pick<'a>(&self, r: &'a Packed) -> &'a Packed {
        r
    }

    fn push(&self, parts: &[Packed], f: impl Fn(&[Packed]) -> Option<Packed>) -> Option<Packed> {
        f(parts)
    }

    fn crf(&self, lang: &Language, w: &[char]) -> Packed {
        lang.crf_read(w)
    }

    fn guessed(&self, r: Packed, _: f64, _: impl FnOnce() -> bool) -> Packed {
        r
    }
}

/// A distribution over at most n readings: the n best label paths of a word, or the n best combinations of its parts.
pub struct Spread(pub usize);

/// Readings with their probabilities: the pick, then the others by probability, one per ipa string. They sum to at most
/// 1.
pub struct Dist(pub Vec<(Packed, f64)>);

impl Dist {
    /// The pick and the readings of mix, equal ipa strings added up, at most n. The pick gets p if mix does not hold it
    /// (a tie the beam cut). Empty readings and readings without probability are left out.
    pub fn new(pick: Packed, p: f64, mix: impl IntoIterator<Item = (Packed, f64)>, n: usize) -> Dist {
        let mut out = vec![(pick, 0.0)];
        for (r, q) in mix {
            if r.is_empty() || q <= 0.0 {
                continue;
            }
            // Sums of rounded terms can pass 1 by about 1e-15.
            match out.iter_mut().find(|x| x.0.ipa() == r.ipa()) {
                Some(x) => x.1 = (x.1 + q).min(1.0),
                None => out.push((r, q.min(1.0))),
            }
        }
        if out[0].1 <= 0.0 {
            out[0].1 = p;
        }
        out[1..].sort_by(|a, b| b.1.total_cmp(&a.1));
        out.truncate(n);
        Dist(out)
    }
}

impl Mode for Spread {
    type R = Dist;

    fn sure(&self, r: Packed) -> Dist {
        Dist(vec![(r, 1.0)])
    }

    fn pick<'a>(&self, r: &'a Dist) -> &'a Packed {
        &r.0[0].0
    }

    fn push(&self, parts: &[Dist], f: impl Fn(&[Packed]) -> Option<Packed>) -> Option<Dist> {
        let picks: Vec<Packed> = parts.iter().map(|d| d.0[0].0.clone()).collect();
        let pick = f(&picks)?;
        let p: f64 = parts.iter().map(|d| d.0[0].1).product();
        // The n most probable combinations of the readings of the parts, by index.
        let mut combos: Vec<(Vec<usize>, f64)> = vec![(vec![], 1.0)];
        for d in parts {
            combos = combos
                .iter()
                .flat_map(|(ix, p)| d.0.iter().enumerate().map(move |(j, x)| ([&ix[..], &[j]].concat(), p * x.1)))
                .collect();
            combos.sort_by(|a, b| b.1.total_cmp(&a.1));
            combos.truncate(self.0);
        }
        let others = combos.into_iter().filter(|(ix, _)| ix.iter().any(|&j| j > 0)).filter_map(|(ix, q)| {
            let rs: Vec<Packed> = ix.iter().zip(parts).map(|(&j, d)| d.0[j].0.clone()).collect();
            f(&rs).map(|r| (r, q))
        });
        Some(Dist::new(pick.clone(), p, std::iter::once((pick, p)).chain(others), self.0))
    }

    fn crf(&self, lang: &Language, w: &[char]) -> Dist {
        self.guessed(lang.crf_spread(w, self.0), 1.0, || lang.known.holds(w))
    }

    fn guessed(&self, mut r: Dist, p: f64, known: impl FnOnce() -> bool) -> Dist {
        r.0.iter_mut().for_each(|x| x.1 *= p);
        let p = r.0[0].1;
        if p < RIGHT && known() {
            r.0[1..].iter_mut().for_each(|x| x.1 *= (1.0 - RIGHT) / (1.0 - p));
            r.0[0].1 = RIGHT;
        }
        r
    }
}

impl Language {
    /// The n most probable readings of w by the CRF and the segmenter, the pick of crf_read first. The readings of the
    /// whole word are mixed with those of its joined parts. The split has weight u = gate·q / (gate·q + r), q the
    /// probability of the best label paths of the parts together and r that of the best path of the word, so u > 1/2 is
    /// the test of crf_read.
    pub fn crf_spread(&self, w: &[char], n: usize) -> Dist {
        if w.is_empty() || !self.crf.in_alphabet(w) {
            return Dist(vec![(Packed::empty(), 1.0)]);
        }
        // The log probability of the best path of a piece, and its readings.
        let read = |w: &[char]| {
            let paths = self.crf.kbest(w, n);
            let mix: Vec<_> = paths.iter().map(|x| (self.stressed(w, x), libm::exp(x.log_prob))).collect();
            (paths[0].log_prob, Dist::new(mix[0].0.clone(), mix[0].1, mix, n))
        };
        let (r, whole) = read(w);
        let Some(c) = &self.compounds else { return whole };
        let Some(parts) = c.split(w, &self.crf.spelling.vowel_letters) else { return whole };
        let (q, parts): (Vec<f64>, Vec<Dist>) = parts.iter().map(|p| read(p)).unzip();
        let Some(split) = Spread(n).push(&parts, |x| Some(self.join(x))) else { return whole };
        let u = 1.0 / (1.0 + libm::exp(r - c.log_gate - q.iter().sum::<f64>()));
        let mut both = [(split, u), (whole, 1.0 - u)];
        both.sort_by(|a, b| b.1.total_cmp(&a.1));
        let (pick, p) = both[0].0.0[0].clone();
        let p = p * both[0].1;
        Dist::new(pick, p, both.into_iter().flat_map(|(d, u)| d.0.into_iter().map(move |(x, q)| (x, u * q))), n)
    }
}
