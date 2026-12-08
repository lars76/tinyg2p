//! The readings of a word with their probabilities, for Reader::read. Language::word reads a word in a mode: Fast carries
//! one reading and is the path of Reader::ipa, Spread carries a distribution over readings and is the path of read.
//! A step that chooses between readings (the CRF and the compound segmenter, Mode::crf) gives probabilities. Every
//! other step is a function of the readings it gets, so the distribution is pushed through it (Mode::push). A reading
//! that no model chose (an exception entry, letter names, a rule) has probability 1 (Mode::sure).
//! - Pick: the reading Fast gives. It is the first reading of a Dist, also where another reading has a higher
//!   probability.

use crate::crf::Reading;
use crate::features::Stress;
use crate::text::Packed;
use crate::word::{Language, add_stress_mark};

/// How Language::word carries a reading.
pub trait Mode {
    type R;
    /// A reading that no model chose.
    fn sure(&self, r: Packed) -> Self::R;
    /// The pick of r. Every decision of word is taken on the pick, as Fast takes it.
    fn pick<'a>(&self, r: &'a Self::R) -> &'a Packed;
    /// The readings f gives for the readings of parts, read independently. None if f gives None for the picks.
    fn push(&self, parts: &[Self::R], f: impl Fn(&[Packed]) -> Option<Packed>) -> Option<Self::R>;
    /// The reading of w, lower-cased letters, by the CRF and the segmenter (Language::crf_read).
    fn crf(&self, lang: &Language, w: &[char]) -> Self::R;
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
        Packed::new(&lang.crf_read(w))
    }
}

/// A distribution over at most n readings. The CRF gives the n best label paths of a word, and a product of parts keeps
/// the n most probable combinations.
pub struct Spread(pub usize);

/// Readings with their probabilities: the pick, then the others by probability, one per ipa string. The probabilities
/// sum to at most 1 up to rounding, as the readings left out keep the rest. Each is at most 1.
pub struct Dist(pub Vec<(Packed, f64)>);

impl Dist {
    /// The pick and the readings of mix, readings with the same ipa string added up, at most n. The pick keeps its
    /// phones. It gets p if mix does not hold it (a tie the beam cut). Empty readings and readings without probability
    /// are left out.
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
        lang.crf_spread(w, self.0)
    }
}

impl Language {
    /// The n most probable readings of w, lower-cased letters, by the CRF and the segmenter, with the pick of crf_read
    /// first. The whole word reads by the n best label paths of the CRF. Where the segmenter splits w, the split reads
    /// by the n best combinations of the n best paths of each piece. The two are mixed with weight
    /// u = gate·q / (gate·q + r) on the split, q the probability of the best piece paths together and r that of the best
    /// path of the whole word, so u > 1/2 is the gate test of crf_read. A split only at hyphens is a rule below the gate
    /// (u = 1) and is not taken above it (u = 0), as in crf_read.
    pub fn crf_spread(&self, w: &[char], n: usize) -> Dist {
        let (crf, spelling) = (&self.crf, &self.crf.spelling);
        if w.is_empty() || !w.iter().all(|c| crf.index.contains_key(c)) {
            return Dist(vec![(Packed::new(&[]), 1.0)]);
        }
        let mark = spelling.stress == Stress::Lexical;
        let marked = |labels: &[&[Box<str>]], q: Option<usize>| {
            Packed::new(&add_stress_mark(labels, w, q.filter(|_| mark), &self.stress_onsets, &spelling.vowel_phones))
        };
        // The CRF reads w and each piece once. The first reading of kbest is that of best, so the pick is the
        // reading of crf_read.
        let whole = crf.kbest(w, n);
        let split = self.compounds.as_ref().and_then(|c| Some((c, c.split(w, &spelling.vowel_letters)?)));
        let pieces: Vec<(&[char], Vec<Reading>)> =
            split.iter().flat_map(|x| x.1.iter().flatten()).map(|p| (&p[..], crf.kbest(p, n))).collect();
        let best =
            |piece: &[char]| pieces.iter().find(|x| x.0 == piece).map_or_else(|| crf.best(piece), |x| x.1[0].clone());
        let pick = Packed::new(&self.crf_pick(w, &whole[0], best));
        let r = whole[0].log_prob;
        let whole: Vec<(Packed, f64)> =
            whole.iter().map(|x| (marked(&x.labels, x.stress), libm::exp(x.log_prob))).collect();
        let Some((c, parts)) = &split else {
            return Dist::new(pick, libm::exp(r), whole, n);
        };
        // The beam of combinations as (labels, stressed letters, log probability). A hyphen between hyphen parts gets
        // the empty label, as in crf_read.
        type Combo<'a> = (Vec<&'a [Box<str>]>, Vec<usize>, f64);
        let mut beam: Vec<Combo> = vec![(vec![], vec![], 0.0)];
        let mut at = pieces.iter();
        for (h, part) in parts.iter().enumerate() {
            if h > 0 {
                beam.iter_mut().for_each(|b| b.0.push(&[][..]));
            }
            for _ in part {
                let rs = &at.next().unwrap().1;
                let mut next = vec![];
                for (labels, stressed, lp) in &beam {
                    for x in rs {
                        let st = stressed.iter().copied().chain(x.stress.map(|q| labels.len() + q)).collect();
                        next.push(([&labels[..], &x.labels[..]].concat(), st, lp + x.log_prob));
                    }
                }
                next.sort_by(|a, b| b.2.total_cmp(&a.2));
                next.truncate(n);
                beam = next;
            }
        }
        let lq = c.log_gate + beam[0].2;
        let u = if parts.iter().all(|x| x.len() == 1) {
            if r < c.log_gate { 1.0 } else { 0.0 }
        } else {
            1.0 / (1.0 + libm::exp(r - lq))
        };
        let p = if u > 0.5 { u * libm::exp(beam[0].2) } else { (1.0 - u) * libm::exp(r) };
        let split = beam.iter().map(|(labels, st, lp)| {
            let q = if c.stress_first { st.first() } else { st.last() };
            (marked(labels, q.copied()), u * libm::exp(*lp))
        });
        Dist::new(pick, p, split.chain(whole.into_iter().map(|(x, q)| (x, (1.0 - u) * q))), n)
    }
}
