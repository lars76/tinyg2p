//! The run record: a token of a run model, cut into units, with passes over it (Run::read):
//! 1. split (Runs::split): the units with the lowest total cost. The earliest start wins a tie.
//! 2. lookup (first_readings): each unit takes the first reading of its row.
//! 3. decide (decide/mod.rs): the decision blocks in file order.
//! 4. join (merge): with the symbol codec a merged character merges into the symbol before it.
//! 5. output (symbol_phones, text_phones): the phones of each unit, then the words. Runs::read_with joins them by the
//!    gap.

use crate::model::classes::GROUP;
use crate::model::runs::{
    Codec, MERGED, NONE, Readings, Row, Runs, Spread, SymbolCodec, TextCodec, Unit, default_symbol, fold_char, text_of,
};
use crate::stages::scan::is_letter;
use std::borrow::Cow;

/// The least probability of another reading that spread gives.
const LEAST: f64 = 1e-3;

/// The choices of a run being read (Run::choose), for read. ipa keeps none.
#[derive(Clone, Default)]
pub struct Trace {
    /// The number of choices so far. force: the choice that takes another option, by its number and the option.
    step: usize,
    pub(crate) force: Option<(usize, usize)>,
    /// Per character the probability of the option taken there, 1 where nothing chose.
    p: Vec<f64>,
    /// The options not taken: character, choice, option, probability.
    others: Vec<(usize, usize, usize, f64)>,
}

/// A run being read: its units, and symbols (raw and current) or text readings.
#[derive(Clone)]
pub struct Run<'a> {
    pub(crate) m: &'a Runs,
    pub(crate) cs: Vec<char>,
    pub(crate) text: String,
    pub(crate) offs: Vec<usize>,
    pub(crate) units: Vec<(usize, usize)>,
    /// The row of each unit, if it is one.
    pub(crate) rows: Vec<Option<&'a Row>>,
    pub(crate) unit_of: Vec<usize>,
    pub(crate) le: usize,
    pub(crate) re: usize,
    pub(crate) raw: Vec<u16>,
    pub(crate) x: Vec<u16>,
    /// Text codec: the reading of each unit.
    pub(crate) rd: Vec<String>,
    /// The syllables (characters with a symbol, merged ones left out), the syllable of each character
    /// (u32::MAX for none), and whether an edge comes before each syllable.
    pub(crate) items: Vec<usize>,
    pub(crate) item_of: Vec<u32>,
    pub(crate) edge_before: Vec<bool>,
    /// The written numbers of the run as letter ranges (the num atom).
    pub(crate) nums: Vec<(usize, usize)>,
    pub(crate) trace: Option<Trace>,
}

impl<'a> Run<'a> {
    /// The run cs between the edge kinds le and re, split into units, with the written numbers nums (the num atom).
    pub fn new(m: &'a Runs, cs: Vec<char>, le: usize, re: usize, nums: &[(usize, usize)]) -> Run<'a> {
        let (text, offs) = text_of(&cs);
        let units = m.split(&cs, &text, &offs);
        let mut unit_of = vec![0; cs.len()];
        for (k, &(a, b)) in units.iter().enumerate() {
            unit_of[a..b].fill(k);
        }
        let n = cs.len();
        let rows = units.iter().map(|&(a, b)| m.rows.get(&text[offs[a]..offs[b]])).collect();
        Run {
            m,
            cs,
            text,
            offs,
            rd: vec![String::new(); units.len()],
            units,
            rows,
            unit_of,
            le,
            re,
            raw: vec![NONE; n],
            x: vec![NONE; n],
            items: vec![],
            item_of: vec![],
            edge_before: vec![],
            nums: nums.to_vec(),
            trace: None,
        }
    }

    /// The option taken at character p: j, or the forced one. probs gives the probability of each option. keep is the
    /// option that leaves the choices before as they are, so they stay with its probability. Without one they are gone.
    pub(crate) fn choose(
        &mut self,
        p: usize,
        j: usize,
        keep: Option<usize>,
        probs: impl FnOnce() -> Vec<f64>,
    ) -> usize {
        let Some(t) = &mut self.trace else { return j };
        t.step += 1;
        match t.force {
            Some((step, i)) if step == t.step => return i,
            Some(_) => return j,
            None => {}
        }
        let probs = probs();
        let (a, b) = if keep.is_some() { (p, p + 1) } else { self.units[self.unit_of[p]] };
        let kept = keep.map_or(0.0, |k| probs[k]);
        for o in t.others.iter_mut().filter(|o| (a..b).contains(&o.0)) {
            o.3 *= kept;
        }
        let old = t.p[p];
        t.p[a..b].fill(1.0);
        let own = |i: usize| probs[i] * if Some(i) == keep { old } else { 1.0 };
        t.p[p] = own(j);
        t.others.extend((0..probs.len()).filter(|&i| i != j).map(|i| (p, t.step, i, own(i))));
        j
    }

    /// read, and per word its probability and its other readings with theirs, of which some can be the same. Another
    /// reading is that of the run read again with one other option (Trace force).
    pub fn spread(mut self) -> Vec<Spread<'a>> {
        let fresh = self.clone();
        self.trace = Some(Trace { p: vec![1.0; self.cs.len()], ..Trace::default() });
        let (units, t) = self.read_traced();
        let t = t.unwrap_or_default();
        let word = |u: Unit<'a>| {
            let p: f64 = t.p[u.0..u.1].iter().product();
            let others = t.others.iter().filter(|o| (u.0..u.1).contains(&o.0) && o.3 >= LEAST);
            let read = |&(at, step, i, q): &(usize, usize, usize, f64)| {
                let mut r = fresh.clone();
                r.trace = Some(Trace { force: Some((step, i)), ..Trace::default() });
                r.read_traced().0.into_iter().find(|x| (x.0, x.1) == (u.0, u.1)).map(|x| (x.2, q * p / t.p[at]))
            };
            let others = others.filter_map(read).collect();
            (u, p, others)
        };
        units.into_iter().map(word).collect()
    }

    pub(crate) fn unit(&self, k: usize) -> &str {
        let (a, b) = self.units[k];
        &self.text[self.offs[a]..self.offs[b]]
    }

    pub(crate) fn real(&self, p: usize) -> bool {
        !matches!(self.x[p], NONE | MERGED)
    }

    /// The name of symbol s ("" with the text codec, which has no symbols).
    pub(crate) fn name(&self, s: u16) -> &'a str {
        self.m.symbols().map_or("", |c| &c.syms.names[s as usize])
    }

    /// Read the run: (start, end, phone items, bare) per word. A word is a unit with phones and the units after it
    /// without phones (a merged 儿, the ー of がー), and of role group also the next units of group letters (ラー メ ン is one
    /// word). A bare word is no row and has no letter (・). It reads as written.
    pub fn read(self) -> Vec<Unit<'a>> {
        self.read_traced().0
    }

    fn read_traced(mut self) -> (Vec<Unit<'a>>, Option<Trace>) {
        self.first_readings();
        self.decide();
        let per = match &self.m.codec {
            Codec::Text(t) => {
                self.split_words(t);
                self.text_phones(t)
            }
            Codec::Symbols(c) => {
                self.merge(c);
                self.symbol_phones(c)
            }
        };
        let group = |a: usize, b: usize| self.cs[a..b].iter().all(|&c| self.m.scan.classes.is(c, GROUP));
        let mut out: Vec<Unit<'a>> = vec![];
        for (k, (&(a, b), mut p)) in self.units.iter().zip(per).enumerate() {
            match out.last_mut() {
                Some(u) if u.1 == a && (p.is_empty() || group(u.0, b)) => {
                    u.1 = b;
                    u.2.append(&mut p);
                }
                _ if !p.is_empty() => {
                    let bare = self.rows[k].is_none() && !self.cs[a..b].iter().any(|&c| is_letter(c));
                    out.push((a, b, p, bare));
                }
                _ => {}
            }
        }
        (out, self.trace)
    }

    /// Lookup: each unit takes the first reading of its row, with the text codec else its characters by the fold table.
    fn first_readings(&mut self) {
        let m = self.m;
        for k in 0..self.units.len() {
            match (&m.codec, self.rows[k]) {
                (Codec::Text(t), None) => {
                    let (a, b) = self.units[k];
                    self.rd[k] = self.cs[a..b].iter().filter_map(|&c| fold_char(&t.fold, c)).collect();
                }
                _ => {
                    let i = match self.rows[k].map_or(&[][..], |r| &r.shares) {
                        [] => 0,
                        s => self.choose(self.units[k].0, 0, None, || s.to_vec()),
                    };
                    self.set_reading(k, i);
                }
            }
        }
    }

    /// Unit k takes reading i of its row, with the symbol codec under its tone row, or the default symbol without a
    /// row.
    pub(crate) fn set_reading(&mut self, k: usize, i: usize) {
        let (a, b) = self.units[k];
        match self.rows[k].map(|r| &r.readings) {
            Some(Readings::Text(t)) => self.rd[k] = t[i].to_string(),
            Some(Readings::Symbols { sym, .. }) => {
                self.raw[a..b].copy_from_slice(&sym[i]);
                for p in a..b {
                    self.x[p] = self.toned(k, p, self.raw[p]);
                }
            }
            None => {
                self.raw[a] = self.m.symbols().map_or(NONE, |c| default_symbol(&c.chars, self.cs[a]));
                self.x[a] = self.raw[a];
            }
        }
    }

    /// s at character p of unit k through the unit's tone row (codec neutral).
    pub(crate) fn toned(&self, k: usize, p: usize, s: u16) -> u16 {
        let (Some(c), Some(Readings::Symbols { tones: Some(t), .. })) =
            (self.m.symbols(), self.rows[k].map(|r| &r.readings))
        else {
            return s;
        };
        let (t, n) = (t[p - self.units[k].0], c.syms.neutral);
        if t == 0 || n == 0 || matches!(s, NONE | MERGED) || t != n && c.syms.tone(s) != n {
            return s;
        }
        c.syms.with_tone(s, t)
    }

    /// Join: a merged character turns the symbol before it into its merged form. Where it cannot (after 嗯, or a 儿 that
    /// merged), it reads its own default symbol.
    fn merge(&mut self, c: &SymbolCodec) {
        let mut last: Option<usize> = None;
        for p in 0..self.cs.len() {
            match self.x[p] {
                MERGED => match last.map(|q| (q, c.syms.merged[self.x[q] as usize])) {
                    Some((q, m)) if m != NONE => self.x[q] = m,
                    _ => {
                        self.x[p] = default_symbol(&c.chars, self.cs[p]);
                        last = (self.x[p] != NONE).then_some(p);
                    }
                },
                NONE => last = None,
                _ => last = Some(p),
            }
        }
    }

    /// Output with the symbol codec: the phones of each character's symbol, or the character itself.
    fn symbol_phones(&self, c: &'a SymbolCodec) -> Vec<Vec<Cow<'a, str>>> {
        let mut per: Vec<Vec<Cow<'a, str>>> = vec![vec![]; self.units.len()];
        for (k, &(a, b)) in self.units.iter().enumerate() {
            for p in a..b {
                match self.x[p] {
                    MERGED => {}
                    NONE => per[k].push(Cow::Owned(self.cs[p].to_string())),
                    s => per[k].extend(c.syms.phones[s as usize].iter().map(|x| Cow::Borrowed(&**x))),
                }
            }
        }
        per
    }

    /// A unit with word starts becomes one unit per word, its reading split at the spaces: の話 ノ ハナシ as の and 話.
    fn split_words(&mut self, t: &TextCodec) {
        if t.starts.is_empty() {
            return;
        }
        let (mut units, mut rows, mut rd) = (vec![], vec![], vec![]);
        for (k, &(a, b)) in self.units.iter().enumerate() {
            let Some(st) = t.starts.get(self.unit(k)) else {
                units.push((a, b));
                rows.push(self.rows[k]);
                rd.push(std::mem::take(&mut self.rd[k]));
                continue;
            };
            let cuts: Vec<usize> = [a].into_iter().chain(st.iter().map(|x| a + x)).chain([b]).collect();
            for (w, r) in cuts.windows(2).zip(self.rd[k].split(' ')) {
                units.push((w[0], w[1]));
                rows.push(self.m.rows.get(&self.text[self.offs[w[0]]..self.offs[w[1]]]));
                rd.push(r.to_string());
            }
        }
        (self.units, self.rows, self.rd) = (units, rows, rd);
    }

    /// Output with the text codec: the IPA table over the run. A unit without reading or row stays as written and the
    /// table starts again after it (カ・ー).
    fn text_phones(&self, t: &'a TextCodec) -> Vec<Vec<Cow<'a, str>>> {
        let mut per: Vec<Vec<Cow<'a, str>>> = vec![vec![]; self.units.len()];
        let (mut s, mut owner) = (vec![], vec![]);
        for (k, r) in self.rd.iter().enumerate() {
            if r.is_empty() && self.rows[k].is_none() {
                t.table.apply(&s, &owner, &mut per);
                (s, owner) = (vec![], vec![]);
            }
            s.extend(r.chars());
            owner.extend(std::iter::repeat_n(k, r.chars().count()));
        }
        t.table.apply(&s, &owner, &mut per);
        for (k, items) in per.iter_mut().enumerate() {
            if items.is_empty() && self.rd[k].is_empty() && self.rows[k].is_none() {
                items.push(Cow::Owned(self.unit(k).to_string()));
            }
        }
        per
    }
}
