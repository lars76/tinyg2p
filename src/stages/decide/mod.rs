//! Stage 6, decide: the decisions inside a run. Blocks run in file order. A block has a target kind, templates,
//! headers:
//! - Targets: char (each character with a symbol, the default) or unit (each unit that is a row).
//! - A template [letter, atom, a, b] gives one feature, the letter and the atom's value at the target. Beyond the run a
//!   value is < or > and the edge kind (class, wclass, shape and kinds give e).
//! - A header: key (the target), labels, biases, scale, min_p, then feature rows with one 8-bit weight per bias. A
//!   label scores its bias plus scale times the weights of the present features. With one bias less than labels, label
//!   0 scores 0. The best label (the first on a tie) is taken if its softmax probability is at least min_p.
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

use crate::dist::{argmax, logaddexp};
use crate::model::load::{finite, refuse, text};
use crate::model::runs::{Codec, MERGED, NO_CLASS, NONE, Row, Runs, TextCodec, tone_digit};
use crate::stages::run::Run;
use crate::stages::scan::LONG;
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
    templates: Vec<(char, Atom, i32, i32)>,
    /// The headers and feature rows (module docs).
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
enum Atom {
    Char,
    /// The characters from a to b.
    Chars,
    /// The templates a and b, joined by nothing. Not of a set.
    Cat,
    /// The templates a and b, joined by |. Not of a set.
    Pair,
    /// The unit, with @offset at 0.
    Unit,
    /// The length of the unit, at most b.
    Len,
    /// The class of a unit of at least b characters, - for a wide class.
    Class,
    /// The code of a wide class, less wide.
    Wclass,
    Shape,
    /// The sorted script kinds of the unit, then its length, at most b.
    Kinds,
    /// The symbol of the row, in a unit of at least b characters.
    Raw,
    /// The place in the unit: S, B, M or E.
    Pos,
    /// The characters to the run edge, at most b.
    Dist,
    /// The units to the run edge, at most b.
    Udist,
    /// The edge mark.
    Mark,
    Inrun,
    /// Whether a symbol is there.
    Real,
    /// 1 for a letter of a written number, else 0.
    Num,
    /// The tone of the syllable a away, merged ones skipped. Ssym and Schar are its symbol and character.
    Stone,
    Ssym,
    Schar,
    /// Sets: the units (bag) or their wide classes (wbag) from offset a, not 0, to the run edge, at most b units.
    Bag,
    Wbag,
}

/// The label of a header: for a unit target the index of a reading of its row, else a change of a symbol.
#[derive(Clone, Copy, PartialEq)]
enum Label {
    Reading(usize),
    Symbol(Change),
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Keep,
    Merge,
    Sym(u16),
}

/// A header line of a block (# key, labels, bias, scale, min_p) with its feature rows.
struct Header {
    labels: Vec<Label>,
    bias: Vec<f64>,
    scale: f64,
    min_p: f64,
    /// Feature to the offset of its weights.
    rows: FxHashMap<Box<str>, u32>,
}

pub struct Block {
    target: Target,
    /// softmax, chain or feet (module docs).
    decision: Decision,
    templates: Vec<(char, Atom, i32, i32)>,
    heads: Vec<Header>,
    by_key: FxHashMap<Box<str>, Vec<u32>>,
    weights: Vec<i8>,
    feet: Option<Feet>,
}

impl Block {
    /// Whether a template reads the written numbers (num), so a run needs its number marks (Runs::number_marks).
    pub fn reads_numbers(&self) -> bool {
        self.templates.iter().any(|t| matches!(t.1, Atom::Num))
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
        for (i, &(l, atom, x, y)) in f.templates.iter().enumerate() {
            let set = |k: i32| matches!(f.templates[k as usize].1, Atom::Bag | Atom::Wbag);
            let earlier = |k: i32| (0..i as i32).contains(&k) && !set(k);
            if matches!(atom, Atom::Cat | Atom::Pair) && !(earlier(x) && earlier(y)) {
                return Err(format!("model template {l}: cat and pair join two earlier templates, not sets"));
            }
            refuse(matches!(atom, Atom::Bag | Atom::Wbag) && x == 0, || {
                format!("model template {l}: a set starts left or right of the target")
            })?;
            // Offsets and caps beyond a piece of a run mean nothing, and chars pushes one value per offset.
            if [x, y].iter().any(|v| v.unsigned_abs() as usize > LONG) {
                return Err(format!("model template {l}: a number beyond {LONG}"));
            }
            let cap = matches!(
                atom,
                Atom::Len
                    | Atom::Class
                    | Atom::Wclass
                    | Atom::Kinds
                    | Atom::Raw
                    | Atom::Dist
                    | Atom::Udist
                    | Atom::Bag
                    | Atom::Wbag
            );
            refuse(cap && y < 0, || format!("model template {l}: a negative cap"))?;
        }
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
        let mut b = Block {
            target,
            decision: f.decision,
            templates: f.templates,
            heads: vec![],
            by_key: FxHashMap::default(),
            weights: vec![],
            feet,
        };
        for line in text(&f.text, binary)?.lines() {
            let bad = || format!("model block line {line:?}");
            if let Some(h) = line.strip_prefix('#') {
                let cols: Vec<&str> = h.split('\t').collect();
                refuse(cols.len() != 5, bad)?;
                let row: Option<&Row> = m.rows.get(cols[0]);
                let label = |x: &str| -> Option<Label> {
                    if target == Target::Unit {
                        let i: usize = x.parse().ok()?;
                        return (i < row?.readings.count()).then_some(Label::Reading(i));
                    }
                    Some(Label::Symbol(match x {
                        "-" => Change::Keep,
                        "r" => Change::Merge,
                        _ => Change::Sym(m.symbols()?.syms.id(x)?),
                    }))
                };
                let labels: Vec<Label> = cols[1].split(' ').map(label).collect::<Option<_>>().ok_or_else(bad)?;
                let bias: Vec<f64> =
                    if cols[2].is_empty() { Some(vec![]) } else { cols[2].split(' ').map(finite).collect() }
                        .ok_or_else(bad)?;
                refuse(bias.len() != labels.len() && bias.len() + 1 != labels.len(), bad)?;
                let (scale, min_p) = (finite(cols[3]).ok_or_else(bad)?, finite(cols[4]).ok_or_else(bad)?);
                b.by_key.entry(cols[0].into()).or_default().push(b.heads.len() as u32);
                b.heads.push(Header { labels, bias, scale, min_p, rows: FxHashMap::default() });
            } else {
                let h = b.heads.last_mut().ok_or_else(bad)?;
                let n = h.bias.len();
                let w = wb.get(*at..*at + n).ok_or("model block weights: truncated")?;
                *at += n;
                if h.rows.insert(line.into(), b.weights.len() as u32).is_some() {
                    return Err(format!("model block line {line:?}: the feature twice"));
                }
                b.weights.extend(w.iter().map(|&x| x as i8));
            }
        }
        Ok(b)
    }

    /// The label of header h for the features at keys in buf, None to keep (below min_p).
    fn pick(&self, h: &Header, buf: &str, keys: &[(usize, usize)]) -> Option<Label> {
        // With one bias less than labels, label 0 scores 0.
        let first = h.labels.len() - h.bias.len();
        let mut z: Vec<f64> = vec![0.0; first];
        z.extend(&h.bias);
        for &(a, b) in keys {
            if let Some(&o) = h.rows.get(&buf[a..b]) {
                for (c, x) in z[first..].iter_mut().enumerate() {
                    *x += self.weights[o as usize + c] as f64 * h.scale;
                }
            }
        }
        let j = argmax(&z);
        // Its probability as numpy computes it.
        let lse = z[1..].iter().fold(z[0], |acc, &x| logaddexp(acc, x));
        (libm::exp(z[j] - lse) >= h.min_p).then_some(h.labels[j])
    }
}

/// A target: its character (None for a unit target), its unit, whether offset 0 is that unit, its first and last
/// character.
#[derive(Clone, Copy)]
struct Tg {
    pos: Option<usize>,
    unit: usize,
    own: bool,
    first: usize,
    last: usize,
}

/// The value of the atom shape: the repeat pattern of a unit's characters (AA, AABB, ABAB, ABB, AAB), else its
/// length, 4+ for four or more.
fn repeat_pattern(u: &[char]) -> String {
    let n = u.len();
    match n {
        2 if u[0] == u[1] => "AA".into(),
        4 if u[0] == u[1] && u[2] == u[3] => "AABB".into(),
        4 if u[..2] == u[2..] => "ABAB".into(),
        3 if u[1] == u[2] => "ABB".into(),
        3 if u[0] == u[1] => "AAB".into(),
        _ if n >= 4 => "4+".into(),
        _ => n.to_string(),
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

    /// Push the value of a template at target t onto v. vals: the byte ranges in v of the values before. False if
    /// absent.
    fn atom(
        &self,
        t: &Tg,
        (_, atom, a, b): (char, Atom, i32, i32),
        vals: &[Option<(usize, usize)>],
        v: &mut String,
    ) -> bool {
        let n = self.cs.len() as isize;
        let at = |o: i32| (if o < 0 { t.first } else { t.last }) as isize + o as isize;
        let ch = |v: &mut String, j: isize| {
            if (0..n).contains(&j) {
                v.push(self.cs[j as usize]);
            } else {
                self.pad(v, j < 0);
            }
        };
        let uidx = |o: i32| (o != 0 || t.own).then_some(t.unit as isize + o as isize);
        let nu = self.units.len() as isize;
        let sym = self.m.symbols();
        match atom {
            Atom::Char => ch(v, at(a)),
            Atom::Chars => (a..=b).for_each(|o| ch(v, at(o))),
            Atom::Cat | Atom::Pair => match (vals[a as usize], vals[b as usize]) {
                (Some(x), Some(y)) => {
                    v.extend_from_within(x.0..x.1);
                    if matches!(atom, Atom::Pair) {
                        v.push('|');
                    }
                    v.extend_from_within(y.0..y.1);
                }
                _ => return false,
            },
            Atom::Unit | Atom::Len | Atom::Class | Atom::Wclass | Atom::Shape | Atom::Kinds => {
                let Some(k) = uidx(a) else { return false };
                if !(0..nu).contains(&k) {
                    match atom {
                        Atom::Class | Atom::Wclass | Atom::Shape | Atom::Kinds => v.push('e'),
                        _ => self.pad(v, k < 0),
                    }
                    return true;
                }
                let k = k as usize;
                let (ua, ub) = self.units[k];
                match atom {
                    Atom::Unit => {
                        v.push_str(self.unit(k));
                        if let (0, Some(p)) = (a, t.pos) {
                            let _ = write!(v, "@{}", p - ua);
                        }
                    }
                    Atom::Len => {
                        let _ = write!(v, "{}", (ub - ua).min(b as usize));
                    }
                    Atom::Class | Atom::Wclass => {
                        if ub - ua < b as usize {
                            return false;
                        }
                        let c = match self.rows[k] {
                            Some(r) => r.readings.class(),
                            None => sym.and_then(|s| s.chars.get(&self.cs[ua])).map_or(NO_CLASS, |c| c.class),
                        };
                        let wide = sym.map_or(NO_CLASS, |s| s.wide);
                        if c == NO_CLASS || c >= wide && matches!(atom, Atom::Class) {
                            v.push('-');
                        } else {
                            let _ = write!(v, "{}", if c >= wide { c - wide } else { c });
                        }
                    }
                    Atom::Shape => v.push_str(&repeat_pattern(&self.cs[ua..ub])),
                    _ => {
                        let mut kinds: Vec<char> =
                            self.cs[ua..ub].iter().map(|&c| self.m.scan.classes.of(c).kind).collect();
                        kinds.sort_unstable();
                        kinds.dedup();
                        v.extend(kinds);
                        let _ = write!(v, "{}", (ub - ua).min(b as usize));
                    }
                }
            }
            Atom::Raw => {
                let Some(p) = t.pos else { return false };
                let (ua, ub) = self.units[t.unit];
                if ub - ua < b as usize {
                    return false;
                }
                match self.raw[p] {
                    NONE => v.push('-'),
                    MERGED => v.push('r'),
                    s => v.push_str(self.name(s)),
                }
            }
            Atom::Pos => {
                let Some(p) = t.pos else { return false };
                let (ua, ub) = self.units[t.unit];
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
            Atom::Dist => {
                let d = if a < 0 { t.first } else { self.cs.len() - 1 - t.last };
                let _ = write!(v, "{}", d.min(b as usize));
            }
            Atom::Udist => {
                let d = if a < 0 { t.unit } else { self.units.len() - 1 - t.unit };
                let _ = write!(v, "{}", d.min(b as usize));
            }
            Atom::Mark => self.pad(v, a < 0),
            // a set has several values (set_features)
            Atom::Bag | Atom::Wbag => return false,
            Atom::Inrun | Atom::Real => {
                let j = at(a);
                let ok = (0..n).contains(&j) && (matches!(atom, Atom::Inrun) || self.real(j as usize));
                v.push(if ok { '1' } else { '0' });
            }
            Atom::Num => {
                let j = at(a);
                let ok = self.nums.iter().any(|&(x, y)| (x as isize..y as isize).contains(&j));
                v.push(if ok { '1' } else { '0' });
            }
            Atom::Stone | Atom::Ssym | Atom::Schar => {
                let Some(p) = t.pos else { return false };
                let i = self.item_of[p];
                if i == u32::MAX {
                    return false;
                }
                let q = if a == 0 { Some(p) } else { self.syllable(i as usize, a) };
                let Some(q) = q else { return false };
                let s = self.x[q];
                match atom {
                    Atom::Stone => v.push(self.name(s).chars().last().unwrap_or('-')),
                    Atom::Ssym => v.push_str(self.name(s)),
                    _ => v.push(self.cs[q]),
                }
            }
        }
        true
    }

    /// The features of block blk at target t (letter and value), as byte ranges in buf, into keys.
    fn features(&self, blk: &Block, t: &Tg, buf: &mut String, keys: &mut Vec<(usize, usize)>) {
        buf.clear();
        keys.clear();
        let mut vals = Vec::with_capacity(blk.templates.len());
        for &tpl in &blk.templates {
            if matches!(tpl.1, Atom::Bag | Atom::Wbag) {
                self.set_features(t, tpl, buf, keys);
                vals.push(None);
                continue;
            }
            let start = buf.len();
            buf.push(tpl.0);
            if self.atom(t, tpl, &vals, buf) {
                keys.push((start, buf.len()));
                vals.push(Some((start + tpl.0.len_utf8(), buf.len())));
            } else {
                buf.truncate(start);
                vals.push(None);
            }
        }
    }

    /// The features of a set template (Atom::Bag, Atom::Wbag) at target t: a key per value, each value once.
    fn set_features(
        &self,
        t: &Tg,
        (l, atom, a, b): (char, Atom, i32, i32),
        buf: &mut String,
        keys: &mut Vec<(usize, usize)>,
    ) {
        let first = keys.len();
        let (mut k, step) = (t.unit as isize + a as isize, if a > 0 { 1 } else { -1 });
        for _ in 0..b {
            if !(0..self.units.len() as isize).contains(&k) {
                break;
            }
            let start = buf.len();
            buf.push(l);
            let ok = match atom {
                Atom::Bag => {
                    buf.push_str(self.unit(k as usize));
                    true
                }
                _ => {
                    let u = Tg { unit: k as usize, own: true, ..*t };
                    self.atom(&u, (l, Atom::Wclass, 0, 0), &[], buf) && &buf[start + l.len_utf8()..] != "-"
                }
            };
            if ok && !keys[first..].iter().any(|&(x, y)| buf[x..y] == buf[start..]) {
                keys.push((start, buf.len()));
            } else {
                buf.truncate(start);
            }
            k += step;
        }
    }

    /// The targets of block blk, each with its key, given to out.
    fn targets(&self, blk: &Block, mut out: impl FnMut(&str, Tg)) {
        if blk.target == Target::Unit {
            for (k, &(a, b)) in self.units.iter().enumerate() {
                if self.rows[k].is_some() {
                    out(self.unit(k), Tg { pos: None, unit: k, own: false, first: a, last: b - 1 });
                }
            }
            return;
        }
        for p in 0..self.cs.len() {
            let t = Tg { pos: Some(p), unit: self.unit_of[p], own: true, first: p, last: p };
            out(self.cs[p].encode_utf8(&mut [0; 4]), t);
        }
    }

    fn apply(&mut self, t: &Tg, label: Label) {
        // A unit target has no character and the label of a reading of its row. Only the symbol codec has the
        // labels of a character.
        let change = match label {
            Label::Reading(i) => return self.set_reading(t.unit, i),
            Label::Symbol(x) => x,
        };
        let (Some(p), Some(c)) = (t.pos, self.m.symbols()) else { return };
        self.x[p] = match change {
            Change::Keep => self.x[p],
            Change::Merge => MERGED,
            // A label with another syllable keeps its own tone (穿着: zhe5 must not become zhe2 by the tone row).
            Change::Sym(s) => {
                let r = self.raw[p];
                let t = c.syms.tone(r);
                if t == 0 || c.syms.with_tone(s, t) == r { self.toned(self.unit_of[p], p, s) } else { s }
            }
        };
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
                    k.apply(&self.cs, &self.units, &mut self.rd);
                }
                continue;
            }
            let mut todo: Vec<(u32, Tg)> = vec![];
            self.targets(blk, |key, t| todo.extend(blk.by_key.get(key).into_iter().flatten().map(|&h| (h, t))));
            todo.sort_by_key(|x| x.0);
            let (mut buf, mut keys) = (String::new(), vec![]);
            for group in todo.chunk_by(|a, b| a.0 == b.0) {
                if blk.target != Target::Unit {
                    self.set_items();
                }
                let h = &blk.heads[group[0].0 as usize];
                let mut picks = vec![];
                for (_, t) in group {
                    if let (Target::Char, Some(p)) = (blk.target, t.pos)
                        && !self.real(p)
                    {
                        continue;
                    }
                    self.features(blk, t, &mut buf, &mut keys);
                    if let Some(l) = blk.pick(h, &buf, &keys) {
                        picks.push((*t, l));
                    }
                }
                for (t, l) in picks {
                    self.apply(&t, l);
                }
            }
        }
    }
}
