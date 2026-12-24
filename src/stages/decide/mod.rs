//! Stage 6, decide: the decisions inside a run. Blocks run in file order. A block has a target kind, templates,
//! headers:
//! - Targets: char (each character with a symbol, the default) or unit (each unit that is a row).
//! - A softmax block has weighted features (weighted.rs). Beyond the run a value is < or > and the edge kind (class
//!   and kinds give e). The best label (the first on a tie) is taken if its probability is at least min_p.
//! - Labels: - keeps, r merges into the symbol before, a symbol sets it (through the unit's tone row), and for a unit
//!   the index of a reading of its row. The targets of one header are decided on the run as it is, then changed
//!   together.
//! - Decision chain has no templates or headers. It runs the chain path (chain.rs).
//! - Decision feet (symbol codec, at most one block) is the 3-3 sandhi by feet. In a stretch without an edge a foot is
//!   first a "pair" character unit with the unit after it, then the other one-character units two by two from the left.
//!   A single one left joins the foot before it. Before tone where[1] a syllable of tone where[0] takes tone "to": in
//!   one unit if it still has the symbol of the reading, across units if both are in one foot, or the right one is the
//!   last of its where[1] syllables, or both are "number" characters.

pub(crate) mod chain;

use crate::dist::{argmax, softmax};
use crate::model::load::{refuse, text};
use crate::model::runs::{Codec, MERGED, NO_CLASS, Row, Runs, TextCodec, tone_digit};
use crate::stages::run::Run;
use crate::stages::weighted::{Atom, Place, Template, Weighted};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use std::fmt::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockFile {
    #[serde(default)]
    target: Target,
    decision: Decision,
    #[serde(default)]
    templates: Vec<Template<Kind>>,
    /// The headers and feature rows (weighted.rs).
    #[serde(default)]
    text: String,
    #[serde(default)]
    feet: Option<FeetFile>,
}

/// The rule of a feet block: the two tones, the tone it sets, the pairing characters and the number characters.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeetFile {
    #[serde(rename = "where")]
    at: (String, String),
    to: String,
    pair: String,
    number: String,
}

struct Feet {
    at: (u8, u8),
    to: u8,
    pair: Vec<char>,
    number: Vec<char>,
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Target {
    #[default]
    Char,
    Unit,
}

#[derive(PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Decision {
    Softmax,
    Chain,
    Feet,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Char,
    /// The unit, with @offset at 0.
    Unit,
    /// The length of the unit, at most b.
    Len,
    /// The class of the unit, - for none.
    Class,
    /// The sorted script kinds of the unit, then its length, at most b.
    Kinds,
    /// The place in the unit: S, B, M or E.
    Pos,
    /// The units to the run edge, at most b.
    Udist,
    /// The edge mark.
    Mark,
    /// Whether a symbol is there.
    Real,
    /// 1 for a letter of a written number, else 0.
    Num,
    /// The tone of the syllable a away, merged ones skipped. Ssym and Schar are its symbol and character.
    Stone,
    Ssym,
    Schar,
}

/// The label of a header (module docs): the index of a reading for a unit target, else a change of a symbol.
#[derive(Clone, Copy, PartialEq)]
enum Label {
    Reading(usize),
    Keep,
    Merge,
    Symbol(u16),
}

pub struct Block {
    target: Target,
    /// softmax, chain or feet (module docs).
    decision: Decision,
    model: Weighted<Kind, Label>,
    feet: Option<Feet>,
}

impl Block {
    /// Whether a template reads the written numbers (num), so a run needs its number marks (Runs::number_marks).
    pub fn reads_numbers(&self) -> bool {
        self.model.templates.iter().any(|t| t.1.iter().any(|x| matches!(x.0, Kind::Num)))
    }

    pub fn new(
        f: BlockFile,
        wb: &[u8],
        at: &mut usize,
        binary: &FxHashMap<String, &[u8]>,
        m: &Runs,
    ) -> Result<Block, String> {
        let (target, chain) = (f.target, f.decision == Decision::Chain);
        let path = matches!(&m.codec, Codec::Text(TextCodec { chain: Some(_), .. }));
        refuse(target == Target::Unit && f.decision != Decision::Softmax, || {
            "model block: target unit needs decision softmax".into()
        })?;
        if chain && (!f.templates.is_empty() || !f.text.is_empty() || !path) {
            return Err("model block: a chain block has no templates or headers, and a chain path".into());
        }
        refuse(f.decision == Decision::Softmax && target == Target::Char && m.symbols().is_none(), || {
            "model block: a softmax block of target char needs the symbol codec".into()
        })?;
        let feet = match (f.feet, f.decision == Decision::Feet) {
            (None, false) => None,
            (Some(r), true) => {
                // A tone: one digit, else 0.
                let tone = |s: &str| if s.len() == 1 { tone_digit(s) } else { 0 };
                let (at, to) = ((tone(&r.at.0), tone(&r.at.1)), tone(&r.to));
                let plain = f.templates.is_empty() && f.text.is_empty();
                let one = m.blocks.iter().all(|b| b.feet.is_none());
                let bad = "model block: a feet block has the symbol codec, no templates or headers, and is alone";
                refuse(!plain || m.symbols().is_none() || !one, || bad.into())?;
                refuse(to == 0 || at.0 == 0 || at.1 == 0, || "model block: feet needs tone digits".into())?;
                Some(Feet { at, to, pair: r.pair.chars().collect(), number: r.number.chars().collect() })
            }
            _ => return Err("model block: feet goes with decision feet".into()),
        };
        let label = |key: &str, x: &str| {
            if target == Target::Unit {
                let row: &Row = m.rows.get(key)?;
                return x.parse().ok().filter(|&i| i < row.readings.count()).map(Label::Reading);
            }
            Some(match x {
                "-" => Label::Keep,
                "r" => Label::Merge,
                _ => Label::Symbol(m.symbols()?.syms.id(x)?),
            })
        };
        let model = Weighted::new(f.templates, text(&f.text, binary)?, wb, at, label)?;
        Ok(Block { target, decision: f.decision, model, feet })
    }
}

/// A target: its character (None for a unit target), its unit, its first and last character. A unit target has no value
/// of a unit at offset 0.
#[derive(Clone, Copy)]
struct Tg {
    pos: Option<usize>,
    unit: usize,
    first: usize,
    last: usize,
}

/// A target of a run being read.
struct Site<'r, 'a>(&'r Run<'a>, &'r Tg);

impl Place<Kind> for Site<'_, '_> {
    fn value(&self, (kind, a, b): Atom<Kind>, v: &mut String) -> bool {
        let Site(run, t) = *self;
        let n = run.cs.len() as isize;
        let at = |o: i32| (if o < 0 { t.first } else { t.last }) as isize + o as isize;
        let ch = |v: &mut String, j: isize| {
            if (0..n).contains(&j) {
                v.push(run.cs[j as usize]);
            } else {
                run.pad(v, j < 0);
            }
        };
        let uidx = |o: i32| (o != 0 || t.pos.is_some()).then_some(t.unit as isize + o as isize);
        let nu = run.units.len() as isize;
        let sym = run.m.symbols();
        match kind {
            Kind::Char => ch(v, at(a)),
            Kind::Unit | Kind::Len | Kind::Class | Kind::Kinds => {
                let Some(k) = uidx(a) else { return false };
                if !(0..nu).contains(&k) {
                    match kind {
                        Kind::Class | Kind::Kinds => v.push('e'),
                        _ => run.pad(v, k < 0),
                    }
                    return true;
                }
                let k = k as usize;
                let (ua, ub) = run.units[k];
                match kind {
                    Kind::Unit => {
                        v.push_str(run.unit(k));
                        if let (0, Some(p)) = (a, t.pos) {
                            let _ = write!(v, "@{}", p - ua);
                        }
                    }
                    Kind::Len => {
                        let _ = write!(v, "{}", (ub - ua).min(b as usize));
                    }
                    Kind::Class => {
                        let c = match run.rows[k] {
                            Some(r) => r.readings.class(),
                            None => sym.and_then(|s| s.chars.get(&run.cs[ua])).map_or(NO_CLASS, |c| c.class),
                        };
                        let _ = if c == NO_CLASS { write!(v, "-") } else { write!(v, "{c}") };
                    }
                    _ => {
                        let mut kinds: Vec<char> =
                            run.cs[ua..ub].iter().map(|&c| run.m.scan.classes.of(c).kind).collect();
                        kinds.sort_unstable();
                        kinds.dedup();
                        v.extend(kinds);
                        let _ = write!(v, "{}", (ub - ua).min(b as usize));
                    }
                }
            }
            Kind::Pos => {
                let Some(p) = t.pos else { return false };
                let (ua, ub) = run.units[t.unit];
                v.push(if ub - ua == 1 {
                    'S'
                } else if p == ua {
                    'B'
                } else if p == ub - 1 {
                    'E'
                } else {
                    'M'
                });
            }
            Kind::Udist => {
                let _ = write!(v, "{}", self.side(a < 0).min(b as usize));
            }
            Kind::Mark => run.pad(v, a < 0),
            Kind::Real => {
                let j = at(a);
                v.push(if (0..n).contains(&j) && run.real(j as usize) { '1' } else { '0' });
            }
            Kind::Num => {
                let j = at(a);
                let ok = run.nums.iter().any(|&(x, y)| (x as isize..y as isize).contains(&j));
                v.push(if ok { '1' } else { '0' });
            }
            Kind::Stone | Kind::Ssym | Kind::Schar => {
                let Some(p) = t.pos else { return false };
                let i = run.item_of[p];
                if i == u32::MAX {
                    return false;
                }
                let q = if a == 0 { Some(p) } else { run.syllable(i as usize, a) };
                let Some(q) = q else { return false };
                let s = run.x[q];
                match kind {
                    Kind::Stone => v.push(run.name(s).chars().last().unwrap_or('-')),
                    Kind::Ssym => v.push_str(run.name(s)),
                    _ => v.push(run.cs[q]),
                }
            }
        }
        true
    }

    fn side(&self, left: bool) -> usize {
        if left { self.1.unit } else { self.0.units.len() - 1 - self.1.unit }
    }
}

/// The decide pass of a run (run.rs Run::read).
impl<'a> Run<'a> {
    fn set_items(&mut self) {
        self.items.clear();
        self.edge_before.clear();
        self.item_of.clear();
        self.item_of.resize(self.cs.len(), u32::MAX);
        let mut prev: Option<usize> = None;
        for p in 0..self.cs.len() {
            if !self.real(p) {
                continue;
            }
            let adjacent = prev.is_some_and(|q| (q + 1..p).all(|r| self.x[r] == MERGED));
            self.item_of[p] = self.items.len() as u32;
            self.items.push(p);
            self.edge_before.push(!adjacent);
            prev = Some(p);
        }
    }

    /// The character of the syllable o syllables from syllable i, None across an edge.
    fn syllable(&self, i: usize, o: i32) -> Option<usize> {
        let mut j = i as isize;
        for _ in 0..o.unsigned_abs() {
            j += o.signum() as isize;
            let edge = if o > 0 { j } else { j + 1 };
            if j < 0 || j as usize >= self.items.len() || self.edge_before[edge as usize] {
                return None;
            }
        }
        Some(self.items[j as usize])
    }

    fn pad(&self, v: &mut String, left: bool) {
        v.push(if left { '<' } else { '>' });
        v.push_str(self.m.scan.name(if left { self.le } else { self.re }, left));
    }

    /// The targets of block blk, each with its key, given to out.
    fn targets(&self, blk: &Block, mut out: impl FnMut(&str, Tg)) {
        if blk.target == Target::Unit {
            for (k, &(a, b)) in self.units.iter().enumerate() {
                if self.rows[k].is_some() {
                    out(self.unit(k), Tg { pos: None, unit: k, first: a, last: b - 1 });
                }
            }
            return;
        }
        for p in 0..self.cs.len() {
            let t = Tg { pos: Some(p), unit: self.unit_of[p], first: p, last: p };
            out(self.cs[p].encode_utf8(&mut [0; 4]), t);
        }
    }

    fn apply(&mut self, t: &Tg, label: Label) {
        // Only the target char, which needs the symbol codec, has the labels of a symbol.
        match (label, t.pos, self.m.symbols()) {
            (Label::Reading(i), ..) => self.set_reading(t.unit, i),
            (Label::Merge, Some(p), _) => self.x[p] = MERGED,
            // A label with another syllable keeps its own tone (穿着: zhe5 must not become zhe2 by the tone row).
            (Label::Symbol(s), Some(p), Some(c)) => {
                let r = self.raw[p];
                let t = c.syms.tone(r);
                let same = t == 0 || c.syms.with_tone(s, t) == r;
                self.x[p] = if same { self.toned(self.unit_of[p], p, s) } else { s };
            }
            _ => {}
        }
    }

    /// A feet block (module docs).
    fn feet(&mut self, f: &Feet) {
        let Some(c) = self.m.symbols() else { return };
        let syms = &c.syms;
        self.set_items();
        let n = self.items.len();
        let (it, edge) = (&self.items, &self.edge_before);
        let single = |p: usize| {
            let (a, b) = self.units[self.unit_of[p]];
            b - a == 1
        };
        let under = |p: usize, w: u8| syms.tone(self.x[p]) == w;
        // The foot of each syllable (usize::MAX for none) and the size of each foot.
        let (mut foot, mut size) = (vec![usize::MAX; n], vec![]);
        for i in 0..n.saturating_sub(1) {
            let (p, q) = (it[i], it[i + 1]);
            let free = foot[i] == usize::MAX && foot[i + 1] == usize::MAX;
            if f.pair.contains(&self.cs[p]) && single(p) && single(q) && !edge[i + 1] && free {
                (foot[i], foot[i + 1]) = (size.len(), size.len());
                size.push(2);
            }
        }
        for i in 0..n {
            if foot[i] != usize::MAX {
                continue;
            }
            let p = it[i];
            if single(p) && i > 0 && !edge[i] && single(it[i - 1]) && foot[i - 1] == usize::MAX {
                (foot[i - 1], foot[i]) = (size.len(), size.len());
                size.push(2);
            }
        }
        for i in 1..n {
            let r = foot[i - 1];
            if foot[i] == usize::MAX
                && single(it[i])
                && !edge[i]
                && single(it[i - 1])
                && r != usize::MAX
                && size[r] == 2
            {
                foot[i] = r;
                size[r] = 3;
            }
        }
        let (a, b) = f.at;
        let mut change = vec![];
        for i in 0..n.saturating_sub(1) {
            let (p, q) = (it[i], it[i + 1]);
            if edge[i + 1] || !(under(p, a) && under(q, b)) {
                continue;
            }
            let k = self.unit_of[p];
            let ok = if k == self.unit_of[q] {
                self.x[p] == self.toned(k, p, self.raw[p])
            } else {
                let last = i + 2 >= n || edge[i + 2] || !under(it[i + 2], b);
                let num = f.number.contains(&self.cs[p]) && f.number.contains(&self.cs[q]);
                last || foot[i] != usize::MAX && foot[i] == foot[i + 1] || num
            };
            if ok {
                change.push(p);
            }
        }
        // A change touches only the left syllable, which no later pair reads in x.
        for p in change {
            self.x[p] = syms.with_tone(self.x[p], f.to);
        }
    }

    /// The decision blocks in file order (module docs).
    pub(crate) fn decide(&mut self) {
        let m: &'a Runs = self.m;
        for blk in &m.blocks {
            if let Some(f) = &blk.feet {
                self.feet(f);
                continue;
            }
            if blk.decision == Decision::Chain {
                if let Codec::Text(TextCodec { chain: Some(k), .. }) = &m.codec {
                    k.apply(self);
                }
                continue;
            }
            let mut todo: Vec<(u32, Tg)> = vec![];
            self.targets(blk, |key, t| todo.extend(blk.model.by_key.get(key).into_iter().flatten().map(|&h| (h, t))));
            todo.sort_by_key(|x| x.0);
            for group in todo.chunk_by(|a, b| a.0 == b.0) {
                if blk.target != Target::Unit {
                    self.set_items();
                }
                let h = &blk.model.heads[group[0].0 as usize];
                let mut picks = vec![];
                for (_, t) in group {
                    if t.pos.is_some_and(|p| !self.real(p)) {
                        continue;
                    }
                    let z = blk.model.score(&[h], &Site(self, t));
                    let j = argmax(&z);
                    if h.min_p == 0.0 || softmax(&z)[j] >= h.min_p {
                        let keep = h.labels.iter().position(|l| *l == Label::Keep);
                        let j = self.choose(t.pos.unwrap_or(t.first), j, keep, || softmax(&z));
                        picks.push((*t, h.labels[j]));
                    }
                }
                for (t, l) in picks {
                    self.apply(&t, l);
                }
            }
        }
    }
}
