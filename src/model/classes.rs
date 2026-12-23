//! Character classes: per code point its roles, its edge kind and its script kind, from the section classes of the
//! model file. The roles are a fixed list (NAMES) and the model lists their characters. In "l'air" the ' has the role
//! apostrophe, so it joins l and air into one word. Raw text is tested by role, a straightened word
//! (Language::straight) by - and '. Unicode facts are not roles: case, letters and digits, combining marks, line
//! breaks, joiners.

use crate::model::load::{refuse, section, unknown, varint};
use rustc_hash::FxHashMap;
use serde::Deserialize;

/// One const per role, the bit 1 << n, and NAMES, the role names of the model file with their bits.
macro_rules! roles {
    ($($(#[$doc:meta])* $role:ident $name:literal $n:literal,)*) => {
        $($(#[$doc])* pub const $role: u16 = 1 << $n;)*
        /// The role names of the model file.
        const NAMES: [(&str, u16); [$($name),*].len()] = [$(($name, $role)),*];
    };
}

roles! {
    /// Joins two runs of letters into one word and sticks to the edge of a key (l'air, dogs').
    APOSTROPHE "apostrophe" 0,
    /// Typed for an apostrophe (l´air). It joins two runs only beside a run of one or two letters.
    ACCENT "accent" 1,
    /// Joins two runs of letters into one word and splits a word into parts (SPD-Politiker).
    HYPHEN "hyphen" 2,
    /// Ends a sentence (. ! ? …).
    STOP "stop" 3,
    /// Ends a stretch of words for the context rules, as a stop does (: ; ) ] » ”).
    CLOSE "close" 4,
    /// Ends a stretch as close does, unless a letter or digit follows it (that "the).
    CLOSE_QUOTE "close_quote" 5,
    /// An opening quote that a context rule bridges (les « experts »).
    OPENING "opening" 6,
    /// A mark that a unit symbol after it takes into its key (°C).
    UNIT "unit" 7,
    /// A mark between two unit symbols (km/h, kW·h).
    UNIT_JOIN "unit_join" 8,
    /// An ordinal indicator after a number and a dot (1.º, 2.ª).
    ORDINAL "ordinal" 9,
    /// A currency sign: a single capital before one is no word (US$).
    CURRENCY "currency" 10,
    /// A modifier letter of a transliterated name that counts as a letter of the alphabet (Hawaiʻi).
    MODIFIER "modifier" 11,
    /// A letter of an unspaced script, read in runs (runs.rs).
    RUN "run" 12,
    /// A run letter whose stretches read as one word, as the units of ラーメン do (stages/run.rs Run::read).
    GROUP "group" 13,
}

/// The classes section of the model file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassesFile {
    /// Role name (NAMES) to the [first, last] ranges of its characters.
    roles: FxHashMap<String, Vec<(char, char)>>,
    /// The edge kinds, for a model that reads runs.
    edges: Option<EdgesFile>,
    /// [first, last, kind]: the script kind of the characters of a range (decide/mod.rs atom kinds). The first range
    /// that holds a character gives its kind.
    #[serde(default)]
    kinds: Vec<(char, char, char)>,
    /// The script kind of the characters of no range of kinds, a space if absent.
    other_kind: Option<char>,
}

/// The kinds of the characters beyond a run.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgesFile {
    names: Vec<String>,
    /// The names of the text edge before and after a run.
    text: (String, String),
    /// "@name" of the binary section with the kind of every code point: the number of ranges, then per range its length
    /// and the index of its kind in names, all varints.
    table: String,
}

/// What a character is to the model: its role bits, the index of its edge kind (0 for a model without edges) and
/// its script kind.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Class {
    pub roles: u16,
    pub edge: u8,
    pub kind: char,
}

/// The class of every code point.
pub struct Classes {
    /// The classes of U+0000 to U+007F.
    ascii: [Class; 128],
    /// The first code point of each range of one class, from U+0000 on, and the class of each range.
    starts: Vec<u32>,
    classes: Vec<Class>,
    /// The edge kind names and the names of the text edges before and after a run.
    pub edge_names: Vec<String>,
    pub edge_text: (String, String),
}

impl Classes {
    pub fn new(f: ClassesFile, binary: &FxHashMap<String, &[u8]>) -> Result<Classes, String> {
        let mut cuts: Vec<u32> = vec![0, 0x110000];
        let mut roles: Vec<(u32, u32, u16)> = vec![];
        for (name, ranges) in &f.roles {
            let bit = NAMES.iter().find(|x| x.0 == name).ok_or_else(|| unknown(&format!("classes role {name:?}")))?.1;
            for &(a, b) in ranges {
                refuse(a > b, || format!("model classes role {name}: the range {a} to {b} is empty"))?;
                roles.push((a as u32, b as u32 + 1, bit));
                cuts.extend([a as u32, b as u32 + 1]);
            }
        }
        if let Some(&(a, b, _)) = f.kinds.iter().find(|x| x.0 > x.1) {
            return Err(format!("model classes kinds: the range {a} to {b} is empty"));
        }
        cuts.extend(f.kinds.iter().flat_map(|&(a, b, _)| [a as u32, b as u32 + 1]));
        let (edges, edge_names, edge_text) = match f.edges {
            Some(e) => (edge_table(&e, binary)?, e.names, e.text),
            None => (vec![(0, 0)], vec![], Default::default()),
        };
        cuts.extend(edges.iter().map(|x| x.0));
        cuts.sort_unstable();
        cuts.dedup();
        let other = f.other_kind.unwrap_or(' ');
        // A sweep over the cuts: per cut the change of the count of each role, and the kind ranges that open or close
        // there. The open one of the lowest index gives the kind.
        let at = |x: u32| cuts.partition_point(|&c| c < x);
        let mut role_step = vec![[0i32; NAMES.len()]; cuts.len()];
        for &(a, b, bit) in &roles {
            role_step[at(a)][bit.trailing_zeros() as usize] += 1;
            role_step[at(b)][bit.trailing_zeros() as usize] -= 1;
        }
        let mut kind_step: Vec<Vec<(usize, bool)>> = vec![vec![]; cuts.len()];
        for (i, &(a, b, _)) in f.kinds.iter().enumerate() {
            kind_step[at(a as u32)].push((i, true));
            kind_step[at(b as u32 + 1)].push((i, false));
        }
        let (mut count, mut open) = ([0i32; NAMES.len()], std::collections::BTreeSet::new());
        let (mut starts, mut classes) = (vec![], vec![]);
        for (i, w) in cuts.windows(2).enumerate() {
            let p = w[0];
            count.iter_mut().zip(&role_step[i]).for_each(|(c, d)| *c += d);
            for &(k, opens) in &kind_step[i] {
                if opens {
                    open.insert(k)
                } else {
                    open.remove(&k)
                };
            }
            let class = Class {
                roles: (0..NAMES.len()).filter(|&k| count[k] > 0).fold(0, |m, k| m | 1 << k),
                edge: edges[edges.partition_point(|x| x.0 <= p) - 1].1,
                kind: open.first().map_or(other, |&k| f.kinds[k].2),
            };
            if classes.last() != Some(&class) {
                starts.push(p);
                classes.push(class);
            }
        }
        let mut out = Classes { ascii: [Class::default(); 128], starts, classes, edge_names, edge_text };
        for c in 0..128u8 {
            out.ascii[c as usize] = out.find(c as u32);
        }
        Ok(out)
    }

    fn find(&self, c: u32) -> Class {
        self.classes[self.starts.partition_point(|&s| s <= c) - 1]
    }

    /// The class of c.
    #[inline]
    pub fn of(&self, c: char) -> Class {
        match self.ascii.get(c as usize) {
            Some(x) => *x,
            None => self.find(c as u32),
        }
    }

    /// Whether c has one of the roles.
    #[inline]
    pub fn is(&self, c: char, roles: u16) -> bool {
        self.of(c).roles & roles != 0
    }
}

/// The edge kind table of the edges section as the first code point of each range and the index of its kind.
fn edge_table(e: &EdgesFile, binary: &FxHashMap<String, &[u8]>) -> Result<Vec<(u32, u8)>, String> {
    refuse(e.names.len() >= 255, || "model classes: too many edge kinds".into())?;
    let b = section(&e.table, "classes edges: table", binary)?;
    let bad = "model edge table: truncated or not covering every code point";
    let (mut at, mut start, mut table) = (0, 0u32, vec![]);
    for _ in 0..varint(b, &mut at).ok_or(bad)? {
        let (len, k) = (varint(b, &mut at).ok_or(bad)?, varint(b, &mut at).ok_or(bad)?);
        refuse(len == 0 || k as usize >= e.names.len() || start > 0x10FFFF, || bad.into())?;
        table.push((start, k as u8));
        start = start.checked_add(len).ok_or(bad)?;
    }
    refuse(start != 0x110000 || at != b.len(), || bad.into())?;
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Roles add up where their ranges overlap. The first range of kinds that holds a character gives its kind.
    #[test]
    fn roles_and_kinds() {
        let f: ClassesFile = serde_json::from_value(serde_json::json!({
            "roles": {"apostrophe": [["'", "'"], ["‘", "’"]], "close_quote": [["’", "’"]], "run": [["一", "鿿"]]},
            "kinds": [["一", "丁", "A"], ["一", "鿿", "K"]],
            "other_kind": "T"
        }))
        .unwrap();
        let c = Classes::new(f, &FxHashMap::default()).unwrap();
        assert!(c.is('\'', APOSTROPHE) && !c.is('\'', CLOSE_QUOTE));
        assert!(c.is('’', APOSTROPHE) && c.is('’', CLOSE_QUOTE) && c.is('‘', APOSTROPHE) && !c.is('‘', CLOSE_QUOTE));
        assert_eq!((c.of('一').kind, c.of('丁').kind, c.of('七').kind, c.of('a').kind), ('A', 'A', 'K', 'T'));
        assert!(c.is('鿿', RUN) && !c.is('\u{a000}', RUN) && c.of('x').roles == 0);
        assert_eq!(c.of('\u{10ffff}').roles, 0);
    }
}
