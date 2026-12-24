//! The chain path of the text codec (a block of decision chain). In a stretch of units that are all chain characters
//! (ja: kanji), each unit of one character is read by a Viterbi over its listed readings: log p(reading | character,
//! place) plus a weight per class of a reading after the class before (ja: on or kun). The repeat mark 々 takes the
//! reading before it through a map. The joins follow the path (ロッ ヒャク to ロッ ピャク). decode reads the compound rows of the
//! unit table.

use crate::dist::{argmax, logaddexp, softmax};
use crate::model::load::{finite, refuse, text};
use crate::model::runs::READING;
use crate::stages::run::Run;
use rustc_hash::FxHashMap;
use serde::Deserialize;

/// The chain section of the text codec.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainFile {
    /// Character ranges [first, last]. A unit of these characters only is a chain unit.
    chars: Vec<(char, char)>,
    /// Per character "character TAB readings joined by |", a reading "base:flags:first,middle,last" with its counts
    /// at the three places of a stretch (first, between, last) and flag letters.
    readings: String,
    /// The flag letters that name a class: a reading is of class 1 + the place of its first such flag, else 0. ja: "k",
    /// kun.
    classes: String,
    /// The transition weights, (classes + 1) squared, the class before major. ja: on on, on kun, kun on, kun kun.
    transitions: Vec<f64>,
    /// Named maps as pairs of characters, from and to. A from of * maps any character.
    maps: FxHashMap<String, String>,
    /// The edit letters of a compound code in the order applied: [letter, place, map], place "first" or "last" for the
    /// character that goes through the map. ja: v voices the first kana, p gives it handakuten, g geminates the last.
    edits: Vec<(char, String, String)>,
    /// The repeat mark and the map that it reads the reading before it through.
    repeat: (char, String),
    /// [mark, map]: after a reading that ends in mark, the next one takes its first character through the map (ja: 六 ロッ
    /// then 百人 ヒャクニン read ロッピャクニン).
    #[serde(default)]
    joins: Vec<(char, String)>,
    /// [a, b]: log p(base | character, place) = log((count at the place + q) / (count of the character at the place
    /// + b)), with q = (count of the base + a / readings of the character) / (count of the character + a).
    smoothing: (f64, f64),
    /// The readings of a character in its lattice, most counted first. At least 1.
    candidates: usize,
    /// Per character more readings, tried only for a bracketed reading that the listed ones do not spell. ja:
    /// KANJIDIC2.
    #[serde(default)]
    gloss: String,
    /// The letters between the parts of a bracketed reading and between the runs it reads (池江 璃花子（いけえ・りかこ）).
    #[serde(default)]
    gloss_skip: String,
}

/// A listed reading of a character (ChainFile readings), a candidate of the path.
struct Candidate {
    base: Box<str>,
    class: usize,
    counts: [f64; 3],
    /// log p(base | character, place) per place (ChainFile smoothing).
    logp: [f64; 3],
}

impl Candidate {
    /// The count of the reading over the three places.
    fn total(&self) -> f64 {
        self.counts.iter().fold(0.0, |s, y| s + y)
    }
}

/// A map of characters, the character that any other one maps to (from *).
struct Map {
    pairs: FxHashMap<char, char>,
    any: Option<char>,
}

impl Map {
    fn get(&self, c: char) -> Option<char> {
        self.pairs.get(&c).copied().or(self.any)
    }
}

pub struct Chain {
    chars: Vec<(char, char)>,
    /// Per character its readings, most counted first (a stable sort).
    rows: FxHashMap<char, Vec<Candidate>>,
    /// ChainFile candidates.
    candidates: usize,
    /// The number of classes, and the transitions.
    classes: usize,
    transitions: Vec<f64>,
    /// The edits: letter, last (else first), map.
    edits: Vec<(char, bool, Map)>,
    repeat: char,
    repeat_map: Map,
    joins: Vec<(char, Map)>,
    /// ChainFile gloss and gloss_skip.
    pub gloss: Gloss,
}

/// The readings of a chain for bracketed readings only (ChainFile gloss and gloss_skip).
pub struct Gloss {
    /// The gloss readings per character.
    more: FxHashMap<char, Vec<Box<str>>>,
    /// The skip letters.
    pub skip: Vec<char>,
}

/// A lattice entry: the base reading ("" keeps the unit's reading), its class, its score.
struct Entry<'a> {
    base: &'a str,
    class: usize,
    score: f64,
    repeat: bool,
}

/// b with its first character (last) through m, if m maps it. None if b is empty and last is set.
fn edit(m: &Map, b: &str, last: bool) -> Option<String> {
    if last {
        let mut r = b.to_string();
        let c = r.pop()?;
        r.push(m.get(c).unwrap_or(c));
        return Some(r);
    }
    Some(match b.chars().next().and_then(|c| m.get(c).map(|v| (c, v))) {
        Some((c, v)) => format!("{v}{}", &b[c.len_utf8()..]),
        None => b.to_string(),
    })
}

impl Chain {
    pub fn new(f: ChainFile, binary: &FxHashMap<String, &[u8]>) -> Result<Chain, String> {
        let mut rows = FxHashMap::default();
        refuse(f.candidates == 0, || "model chain: candidates must be at least 1".into())?;
        let map = |name: &str| {
            let s = f.maps.get(name).ok_or_else(|| format!("model chain: no map {name}"))?;
            let cs: Vec<char> = s.chars().collect();
            if !cs.len().is_multiple_of(2) {
                return Err(format!("model chain: map {name} is no list of pairs"));
            }
            let any = cs.chunks(2).find(|p| p[0] == '*').map(|p| p[1]);
            let pairs = cs.chunks(2).filter(|p| p[0] != '*').map(|p| (p[0], p[1])).collect();
            Ok(Map { pairs, any })
        };
        let mut edits = vec![];
        for (c, place, m) in &f.edits {
            let last = match place.as_str() {
                "first" => false,
                "last" => true,
                _ => return Err(format!("model chain: edit {c} at no place {place:?}")),
            };
            refuse(c.is_ascii_digit(), || format!("model chain: edit letter {c} is a digit"))?;
            edits.push((*c, last, map(m)?));
        }
        let classes = f.classes.chars().count() + 1;
        if f.transitions.len() != classes * classes {
            return Err("model chain: transitions must be (classes + 1) squared".into());
        }
        for line in text(&f.readings, binary)?.lines() {
            let bad = || format!("model chain line {line:?}");
            let (c, parts) = line.split_once('\t').ok_or_else(bad)?;
            let c: char = c.parse().map_err(|_| bad())?;
            let mut row = vec![];
            for p in parts.split('|') {
                let mut it = p.split(':');
                let (Some(b), Some(flags), Some(n), None) = (it.next(), it.next(), it.next(), it.next()) else {
                    return Err(bad());
                };
                if b.chars().count() > READING {
                    return Err(format!("model chain line {line:?}: a reading of over {READING} characters"));
                }
                let count = |x: &str| finite(x).filter(|x| *x >= 0.0).ok_or_else(bad);
                let n: Vec<f64> = n.split(',').map(count).collect::<Result<_, _>>()?;
                let counts: [f64; 3] = n.try_into().map_err(|_| bad())?;
                let class = f.classes.chars().position(|k| flags.contains(k)).map_or(0, |k| k + 1);
                row.push(Candidate { base: b.into(), class, counts, logp: [0.0; 3] });
            }
            let mut bases: Vec<&str> = row.iter().map(|x| &*x.base).collect();
            bases.sort_unstable();
            refuse(bases.windows(2).any(|w| w[0] == w[1]), || format!("model chain line {line:?}: a reading twice"))?;
            let (a, b) = f.smoothing;
            let tot_pl: [f64; 3] = std::array::from_fn(|pl| row.iter().fold(0.0, |s, x| s + x.counts[pl]));
            let tot = row.iter().fold(0.0, |s, x| s + x.total());
            let n = row.len() as f64;
            for r in &mut row {
                let pall = r.total() / (tot + a) + a / (tot + a) / n;
                r.logp = std::array::from_fn(|pl| libm::log((r.counts[pl] + pall) / (tot_pl[pl] + b)));
            }
            row.sort_by(|a, b| b.total().total_cmp(&a.total()));
            refuse(rows.insert(c, row).is_some(), || format!("model chain: a second line of {c}"))?;
        }
        if f.transitions.iter().chain([&f.smoothing.0, &f.smoothing.1]).any(|x| !x.is_finite()) {
            return Err("model chain: a transition or smoothing weight is no number".into());
        }
        let mut gloss = FxHashMap::default();
        for line in text(&f.gloss, binary)?.lines() {
            let bad = || format!("model chain gloss line {line:?}");
            let (c, parts) = line.split_once('\t').ok_or_else(bad)?;
            let c: char = c.parse().map_err(|_| bad())?;
            let rs: Vec<Box<str>> = parts.split('|').map(Box::from).collect();
            refuse(rs.iter().any(|r| r.is_empty() || r.chars().count() > READING), bad)?;
            refuse(gloss.insert(c, rs).is_some(), || format!("model chain: a second gloss line of {c}"))?;
        }
        Ok(Chain {
            chars: f.chars,
            rows,
            candidates: f.candidates,
            classes,
            transitions: f.transitions,
            edits,
            repeat: f.repeat.0,
            repeat_map: map(&f.repeat.1)?,
            joins: f.joins.iter().map(|(c, m)| Ok((*c, map(m)?))).collect::<Result<_, String>>()?,
            gloss: Gloss { more: gloss, skip: f.gloss_skip.chars().collect() },
        })
    }

    /// The characters the chain path can read: the characters with readings and the repeat mark.
    pub fn letters(&self) -> impl Iterator<Item = char> + '_ {
        self.rows.keys().copied().chain([self.repeat])
    }

    /// Whether c is the repeat mark or a chain character with readings.
    pub fn reads(&self, c: char) -> bool {
        c == self.repeat || self.rows.contains_key(&c) && self.chars.iter().any(|&(a, b)| (a..=b).contains(&c))
    }

    /// Whether a bracketed reading may spell c: reads, or a chain character with gloss readings.
    pub fn gloss_reads(&self, c: char) -> bool {
        self.reads(c) || self.gloss.more.contains_key(&c) && self.chars.iter().any(|&(a, b)| (a..=b).contains(&c))
    }

    /// A reading of the characters w that spells g, letter by letter or where same says so (a long mark for a vowel):
    /// per character a listed reading, then with more a gloss reading, as it is or through one edit at each end. None
    /// if none.
    pub fn spell(&self, w: &[char], g: &[char], same: &impl Fn(char, char) -> bool, more: bool) -> Option<String> {
        self.spell_at(w, g, same, (0, 0, "", more), &mut FxHashMap::default())
    }

    /// spell from character i of w and letter p of g, with prev the base reading of the character before.
    fn spell_at(
        &self,
        w: &[char],
        g: &[char],
        same: &impl Fn(char, char) -> bool,
        (i, p, prev, more): (usize, usize, &str, bool),
        memo: &mut FxHashMap<(usize, usize, String), Option<String>>,
    ) -> Option<String> {
        let Some(&c) = w.get(i) else { return (p == g.len()).then(String::new) };
        let key = (i, p, if c == self.repeat { prev.to_string() } else { String::new() });
        if let Some(x) = memo.get(&key) {
            return x.clone();
        }
        let mut bases: Vec<String> = match self.rows.get(&c) {
            _ if c == self.repeat => [Some(prev.to_string()), edit(&self.repeat_map, prev, false)]
                .into_iter()
                .flatten()
                .filter(|_| !prev.is_empty())
                .collect(),
            Some(row) => row.iter().map(|r| r.base.to_string()).collect(),
            None => vec![],
        };
        if more && c != self.repeat {
            bases.extend(self.gloss.more.get(&c).into_iter().flatten().map(|r| r.to_string()));
        }
        let fits = |f: &str| {
            let n = f.chars().count();
            !f.is_empty() && p + n <= g.len() && f.chars().zip(&g[p..]).all(|(x, &y)| x == y || same(x, y))
        };
        let mut res = None;
        'all: for b in &bases {
            let mut forms = vec![b.clone()];
            forms.extend(self.edits.iter().filter_map(|(_, last, m)| edit(m, b, *last)));
            for (_, _, m1) in self.edits.iter().filter(|e| !e.1) {
                forms.extend(
                    self.edits.iter().filter(|e| e.1).filter_map(|(_, _, m2)| edit(m2, &edit(m1, b, false)?, true)),
                );
            }
            let mut seen = rustc_hash::FxHashSet::default();
            for f in forms.into_iter().filter(|f| seen.insert(f.clone()) && fits(f)) {
                if let Some(rest) = self.spell_at(w, g, same, (i + 1, p + f.chars().count(), b, more), memo) {
                    res = Some(f + &rest);
                    break 'all;
                }
            }
        }
        memo.insert(key, res.clone());
        res
    }

    /// The reading of a compound row w of code "!code": per character the index of a candidate, then its edit letters.
    pub fn decode(&self, w: &str, code: &str) -> Option<String> {
        let code: Vec<char> = code.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        for c in w.chars() {
            let row = self.rows.get(&c)?;
            let k = code.get(i)?.to_digit(10)? as usize;
            let mut j = i + 1;
            while j < code.len() && !code[j].is_ascii_digit() {
                j += 1;
            }
            let mut r = row.iter().take(self.candidates).nth(k)?.base.to_string();
            let marks = &code[i + 1..j];
            for (_, last, m) in self.edits.iter().filter(|e| marks.contains(&e.0)) {
                r = edit(m, &r, *last)?;
            }
            out.push_str(&r);
            i = j;
        }
        (i == code.len()).then_some(out)
    }

    /// Per character of lat the probability of each entry: sums forward and backward over the paths of path.
    fn marginals(&self, lat: &[Vec<Entry>]) -> Vec<Vec<f64>> {
        let step = |p: &Entry, e: &Entry| {
            if p.repeat || e.repeat { 0.0 } else { self.transitions[p.class * self.classes + e.class] }
        };
        let sum = |x: Vec<f64>| x[1..].iter().fold(x[0], |s, &y| logaddexp(s, y));
        let mut out: Vec<Vec<f64>> = vec![lat[0].iter().map(|e| e.score).collect()];
        for i in 1..lat.len() {
            let at =
                |e: &Entry| e.score + sum(lat[i - 1].iter().zip(&out[i - 1]).map(|(p, s)| s + step(p, e)).collect());
            out.push(lat[i].iter().map(at).collect());
        }
        let mut back = vec![0.0; lat[lat.len() - 1].len()];
        for i in (0..lat.len()).rev() {
            if let Some(next) = lat.get(i + 1) {
                let at = |p: &Entry| sum(next.iter().zip(&back).map(|(e, s)| s + e.score + step(p, e)).collect());
                back = lat[i].iter().map(at).collect();
            }
            out[i].iter_mut().zip(&back).for_each(|(x, y)| *x += y);
        }
        out.iter().map(|x| softmax(x)).collect()
    }

    /// The lattice of chars at places and the entry of each by the Viterbi. The base "" keeps the unit's reading.
    fn path<'a>(&'a self, chars: &[char], places: &[usize]) -> (Vec<Vec<Entry<'a>>>, Vec<usize>) {
        let lat: Vec<Vec<Entry>> = chars
            .iter()
            .zip(places)
            .map(|(&c, &pl)| {
                if c == self.repeat {
                    return vec![Entry { base: "", class: 0, score: 0.0, repeat: true }];
                }
                let Some(row) = self.rows.get(&c) else {
                    return vec![Entry { base: "", class: 0, score: 0.0, repeat: false }];
                };
                let entry =
                    |r: &'a Candidate| Entry { base: &r.base, class: r.class, score: r.logp[pl], repeat: false };
                row.iter().take(self.candidates).map(entry).collect()
            })
            .collect();
        let mut best: Vec<f64> = lat[0].iter().map(|e| e.score).collect();
        let mut backs: Vec<Vec<usize>> = vec![];
        for i in 1..lat.len() {
            let (mut nb, mut bk) = (vec![], vec![]);
            for e in &lat[i] {
                let sc: Vec<f64> = lat[i - 1]
                    .iter()
                    .zip(&best)
                    .map(|(p, &s)| {
                        s + if p.repeat || e.repeat { 0.0 } else { self.transitions[p.class * self.classes + e.class] }
                    })
                    .collect();
                let j = argmax(&sc);
                nb.push(sc[j] + e.score);
                bk.push(j);
            }
            backs.push(bk);
            best = nb;
        }
        let mut j = argmax(&best);
        let mut path = vec![j];
        for i in (1..lat.len()).rev() {
            j = backs[i - 1][j];
            path.push(j);
        }
        path.reverse();
        (lat, path)
    }

    /// Read the chain path of a run.
    pub fn apply(&self, run: &mut Run) {
        let (chars, units) = (run.cs.clone(), run.units.clone());
        let n = units.len();
        let in_chain = |c: &char| self.chars.iter().any(|&(x, y)| (x..=y).contains(c));
        let chain: Vec<bool> = units.iter().map(|&(a, b)| chars[a..b].iter().all(in_chain)).collect();
        let single = |k: usize| chain[k] && units[k].1 - units[k].0 == 1;
        // The place of unit k in its stretch: 0 first, 2 last, 1 between.
        let place = |k: usize| match (k > 0 && chain[k - 1], k + 1 < n && chain[k + 1]) {
            (false, _) => 0,
            (true, false) => 2,
            (true, true) => 1,
        };
        let on: Vec<usize> =
            (0..n).filter(|&k| single(k) && (k > 0 && single(k - 1) || k + 1 < n && single(k + 1))).collect();
        for group in on.chunk_by(|a, b| a + 1 == *b) {
            let cs: Vec<char> = group.iter().map(|&k| chars[units[k].0]).collect();
            let pl: Vec<usize> = group.iter().map(|&k| place(k)).collect();
            let (lat, path) = self.path(&cs, &pl);
            let mut probs = if run.trace.as_ref().is_some_and(|t| t.force.is_none()) {
                self.marginals(&lat)
            } else {
                vec![vec![]; lat.len()]
            };
            for (i, (&k, j)) in group.iter().zip(path).enumerate() {
                let one = lat[i].len() == 1;
                let j = if one { j } else { run.choose(units[k].0, j, None, || std::mem::take(&mut probs[i])) };
                let rd = &mut run.rd;
                let b = match (!lat[i][j].repeat).then_some(lat[i][j].base) {
                    Some(b) => b.to_string(),
                    // The repeat mark reads the character before it through the repeat map, only after a unit of one.
                    None if k > 0 && units[k - 1].1 - units[k - 1].0 == 1 => {
                        edit(&self.repeat_map, &rd[k - 1], false).unwrap_or_default()
                    }
                    None => String::new(),
                };
                if !b.is_empty() {
                    rd[k] = b;
                }
            }
        }
        let rd = &mut run.rd;
        for k in 1..n {
            for (mark, m) in &self.joins {
                if chain[k - 1] && rd[k - 1].ends_with(*mark) {
                    rd[k] = edit(m, &rd[k], false).unwrap_or_default();
                }
            }
        }
    }
}
