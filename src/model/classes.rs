//! Character classes: per code point its roles, its edge kind and its script kind, from the section classes of the
//! model file. The roles are a fixed list (NAMES) and the model lists their characters. In "l'air" the ' has the role
//! apostrophe, so it joins l and air into one word. Raw text is tested by role, a straightened word
//! (Language::straight) by - and '. Unicode facts are not roles: case, letters and digits, combining marks, line
//! breaks, joiners.

use crate::model::load::{refuse, unknown};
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
}

/// The classes section of the model file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassesFile {
    /// Role name (NAMES) to the [first, last] ranges of its characters.
    roles: FxHashMap<String, Vec<(char, char)>>,
}

/// What a character is to the model: its role bits.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Class {
    pub roles: u16,
}

/// The class of every code point.
pub struct Classes {
    /// The classes of U+0000 to U+007F.
    ascii: [Class; 128],
    /// The first code point of each range of one class, from U+0000 on, and the class of each range.
    starts: Vec<u32>,
    classes: Vec<Class>,
}

impl Classes {
    pub fn new(f: ClassesFile) -> Result<Classes, String> {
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
        cuts.sort_unstable();
        cuts.dedup();
        // A sweep over the cuts: per cut the change of the count of ranges of each role.
        let at = |x: u32| cuts.partition_point(|&c| c < x);
        let mut role_step = vec![[0i32; NAMES.len()]; cuts.len()];
        for &(a, b, bit) in &roles {
            role_step[at(a)][bit.trailing_zeros() as usize] += 1;
            role_step[at(b)][bit.trailing_zeros() as usize] -= 1;
        }
        let mut count = [0i32; NAMES.len()];
        let (mut starts, mut classes) = (vec![], vec![]);
        for (i, w) in cuts.windows(2).enumerate() {
            let p = w[0];
            count.iter_mut().zip(&role_step[i]).for_each(|(c, d)| *c += d);
            let class = Class { roles: (0..NAMES.len()).filter(|&k| count[k] > 0).fold(0, |m, k| m | 1 << k) };
            if classes.last() != Some(&class) {
                starts.push(p);
                classes.push(class);
            }
        }
        let mut out = Classes { ascii: [Class::default(); 128], starts, classes };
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Roles add up where their ranges overlap. The first range of kinds that holds a character gives its kind.
    #[test]
    fn roles_of_ranges() {
        let f: ClassesFile = serde_json::from_value(serde_json::json!({
            "roles": {"apostrophe": [["'", "'"], ["‘", "’"]], "close_quote": [["’", "’"]]}
        }))
        .unwrap();
        let c = Classes::new(f).unwrap();
        assert!(c.is('\'', APOSTROPHE) && !c.is('\'', CLOSE_QUOTE));
        assert!(c.is('’', APOSTROPHE) && c.is('’', CLOSE_QUOTE) && c.is('‘', APOSTROPHE) && !c.is('‘', CLOSE_QUOTE));
        assert_eq!(c.of('\u{10ffff}').roles, 0);
    }
}
