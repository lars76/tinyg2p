//! The spell pass: a word in the letters of another alphabet (Latin in Japanese or Korean text) is written in the
//! model's script before the reader reads the text (text/mod.rs Composed::numbered). ATM becomes エーティーエム, LG에서 엘지에서. A
//! sign alone between two words becomes its word (Salt & Pepper), and so does one in a name of capitals (R&D). The letters
//! and words are data of the spell section.

use crate::model::load::refuse;
use crate::stages::numbers::is_digit;
use crate::stages::rewritten;
use crate::stages::scan::{letters_end, line_breaks, own_address, space};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The spell section of the model file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpellFile {
    /// Lower-case letter (or sign such as &) to its name in the model's script.
    #[serde(default)]
    letters: FxHashMap<char, String>,
    /// Sign to the word it is where it stands alone between two words (& to and), a sign that is no letter.
    #[serde(default)]
    signs: FxHashMap<char, String>,
    /// Lower-case word to its spelling in the model's script (nato to ナトー). A word that ends in a full stop takes the
    /// stop in (vol.). An apostrophe is ' (don't).
    #[serde(default)]
    words: FxHashMap<String, String>,
    /// The most letters of a word in capitals that is spelled by its letters. 0: no limit.
    #[serde(default)]
    longest: usize,
}

/// The spell pass of a model (SpellFile).
pub struct Spell {
    letters: FxHashMap<char, Box<str>>,
    signs: FxHashMap<char, String>,
    words: FxHashMap<Box<str>, Box<str>>,
    longest: usize,
}

impl Spell {
    pub fn new(f: SpellFile) -> Result<Spell, String> {
        refuse(f.letters.is_empty() && f.signs.is_empty(), || "model spell: no letters and no signs".into())?;
        for (c, v) in &f.signs {
            let bad = c.is_alphanumeric() || c.is_whitespace() || v.is_empty() || f.letters.contains_key(c);
            refuse(bad, || format!("model spell sign {c}: a letter, a space or empty"))?;
        }
        for (&c, v) in &f.letters {
            refuse(!c.to_lowercase().eq([c]) || v.is_empty(), || {
                format!("model spell letter {c}: not lower case or empty")
            })?;
        }
        let spell = Spell {
            letters: f.letters.into_iter().map(|(c, v)| (c, v.into())).collect(),
            signs: f.signs,
            words: FxHashMap::default(),
            longest: f.longest,
        };
        let mut words = FxHashMap::default();
        for (w, v) in f.words {
            let known = |c| c == '\'' || spell.letters.contains_key(&c);
            let bad = v.is_empty() || !w.strip_suffix('.').unwrap_or(&w).chars().all(known);
            refuse(bad, || format!("model spell word {w}: a character that is no letter of the table, or empty"))?;
            words.insert(w.into(), v.into());
        }
        Ok(Spell { words, ..spell })
    }

    /// Whether the table has a name for the lower-case letter c.
    pub fn names(&self, c: char) -> bool {
        self.letters.contains_key(&c)
    }

    /// The letter of the table that c is in lower case, also in full width (Ａ). Other compatibility forms (Ⅰ, ℓ) are
    /// none.
    fn letter(&self, c: char) -> Option<char> {
        let c = if ('\u{ff01}'..='\u{ff5e}').contains(&c) { char::from_u32(c as u32 - 0xfee0)? } else { c };
        let mut k = c.to_lowercase();
        let (Some(x), None) = (k.next(), k.next()) else { return None };
        self.letters.contains_key(&x).then_some(x)
    }

    /// Whether c next to a word keeps it as written: a digit that the number pass leaves (MP3a), a mark, or a table
    /// letter with marks or in another form (é, Ⅱ).
    fn blocks(&self, c: char) -> bool {
        is_digit(c)
            || is_combining_mark(c)
            || self.letter(c).is_none() && c.nfkd().next().and_then(|x| self.letter(x)).is_some()
    }

    /// The spelling of the word w, written as ws: its row of words, else its letters if it is one letter or in capitals
    /// of at most longest letters and has no apostrophe, else none.
    fn spelled(&self, ws: &str, w: &[char]) -> Option<String> {
        let key: String = w.iter().collect();
        if let Some(v) = self.words.get(&*key) {
            return Some(v.to_string());
        }
        let n = ws.chars().filter(|c| c.is_alphabetic()).count();
        let caps = ws.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase);
        (!w.contains(&'\'') && (n == 1 || caps && (self.longest == 0 || n <= self.longest)))
            .then(|| w.iter().map(|c| &*self.letters[c]).collect())
    }

    /// s with each word of table letters and each sign alone between two words of a line written in the model's script,
    /// a sign inside a name of capitals (R&D, AT&T) as its word with hyphens, and their spans [start, end, new start,
    /// new end] in bytes, None if none changes. A word may have inner apostrophes. It stays where a character beside it
    /// blocks it (blocks) or free(start, end) is false (a number).
    pub fn rewrite(&self, s: &str, free: impl Fn(usize, usize) -> bool) -> Option<(String, Vec<[usize; 4]>)> {
        let mut edits = vec![];
        // The end of the last address or tag (scan.rs), whose words stay as written.
        let (mut address, mut memo) = (0, (0, None));
        let cs: Vec<(usize, char)> = s.char_indices().collect();
        // Whether the line has a letter or digit before i, and the next letter, digit or line end from i on.
        let line_end = |c: char| line_breaks(c, false) > 0;
        let (mut word, mut next) = (false, 0);
        let mut i = 0;
        while i < cs.len() {
            let c = cs[i].1;
            let spaced = |k: usize| cs.get(k).is_some_and(|x| space(x.1));
            if let Some(v) = self.signs.get(&c)
                && word
                && spaced(i - 1)
                && spaced(i + 1)
            {
                if next < i {
                    next = i + cs[i..].iter().take_while(|x| !x.1.is_alphanumeric() && !line_end(x.1)).count();
                }
                if cs.get(next).is_some_and(|x| x.1.is_alphanumeric()) {
                    edits.push((cs[i].0, cs[i].0 + c.len_utf8(), v.clone()));
                }
            }
            if let Some(v) = self.signs.get(&c)
                && capitals(cs[..i].iter().rev())
                && capitals(cs[i + 1..].iter())
                && free(cs[i].0, cs[i].0 + c.len_utf8())
            {
                edits.push((cs[i].0, cs[i].0 + c.len_utf8(), format!("-{v}-")));
            }
            word = !line_end(c) && (word || c.is_alphanumeric());
            if self.letter(c).is_none() {
                i += 1;
                continue;
            }
            let a = cs[i].0;
            let b = letters_end(s, a, |c| self.letter(c).is_some(), |c| "'’".contains(c));
            let j = i + s[a..b].chars().count();
            if a >= address {
                address = own_address(s, a, |c| c.is_alphabetic() && self.letter(c).is_none(), &mut memo).unwrap_or(a);
            }
            // A digit of a number that is written as words blocks nothing (J1, B2B).
            let blocks = |x: &(usize, char)| self.blocks(x.1) && !(is_digit(x.1) && !free(x.0, x.0 + 1));
            let beside = i > 0 && blocks(&cs[i - 1]) || cs.get(j).is_some_and(blocks);
            let w: Vec<char> = cs[i..j].iter().map(|x| self.letter(x.1).unwrap_or('\'')).collect();
            let dot = s[b..].starts_with('.').then(|| w.iter().chain(&['.']).collect::<String>());
            let dotted = dot.and_then(|k| self.words.get(&*k));
            if a >= address
                && !beside
                && s[a..b].chars().any(char::is_alphabetic)
                && free(a, b)
                && let Some(v) = dotted.map(|v| v.to_string()).or_else(|| self.spelled(&s[a..b], &w))
            {
                edits.push((a, b + usize::from(dotted.is_some()), v));
            }
            i = j;
        }
        (!edits.is_empty()).then(|| rewritten(s, &edits))
    }
}

/// Whether the characters of cs, from a sign outward, start with one to three capitals that no other letter or digit
/// follows (the R and the D of R&D, not the F of F&amp).
fn capitals<'a>(cs: impl Iterator<Item = &'a (usize, char)>) -> bool {
    let word: Vec<char> = cs.map(|x| x.1).take_while(|c| c.is_alphanumeric()).take(4).collect();
    (1..=3).contains(&word.len()) && word.iter().all(|c| c.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spell(longest: usize) -> Spell {
        let letters = [('a', "A_"), ('b', "B_"), ('c', "C_"), ('&', "+")].map(|(c, v)| (c, v.to_string()));
        let words = [("cab", "KAB"), ("ab.", "ABBR")].map(|(w, v)| (w.to_string(), v.to_string()));
        Spell::new(SpellFile {
            letters: letters.into_iter().collect(),
            signs: FxHashMap::default(),
            words: words.into_iter().collect(),
            longest,
        })
        .unwrap()
    }

    fn out(s: &Spell, text: &str) -> String {
        s.rewrite(text, |_, _| true).map_or(text.to_string(), |x| x.0)
    }

    /// A word of the table in any case reads by it, one letter or a word in capitals by the letters, any other stays. A
    /// digit, a mark or a table letter in another form (á) beside a word keeps it, and so does free.
    #[test]
    fn words_letters_and_what_stays() {
        let s = spell(0);
        assert_eq!(out(&s, "x CAB, Cab, cab"), "x KAB, KAB, KAB");
        assert_eq!(out(&s, "AB&C ａ ＢＡ bc Bc"), "A_B_+C_ A_ B_A_ bc Bc");
        assert_eq!(out(&s, "AB2 3BA Bá & AⅠ AⅭ A\u{301}B"), "AB2 3BA Bá & A_Ⅰ AⅭ A\u{301}B");
        assert_eq!(s.rewrite("AB", |a, b| (a, b) != (0, 2)), None);
        assert_eq!(s.rewrite("xAB", |_, _| true), Some(("xA_B_".to_string(), vec![[1, 3, 1, 5]])));
        assert_eq!(out(&spell(2), "AB ABC CAB"), "A_B_ ABC KAB");
    }

    /// A word with an apostrophe reads by its row, else it stays whole: its parts are no words.
    #[test]
    fn apostrophes() {
        let letters = [('a', "A_"), ('b', "B_"), ('&', "AND_")].map(|(c, v)| (c, v.to_string())).into_iter().collect();
        let words = [("ab'a".to_string(), "ABA".to_string())].into_iter().collect();
        let s = Spell::new(SpellFile { letters, signs: FxHashMap::default(), words, longest: 0 }).unwrap();
        assert_eq!(out(&s, "Ab’a AB'B b'a 'a' A' &'a"), "ABA AB'B b'a 'A_' A_' &'a");
    }

    /// A word key with a full stop takes the stop in. A digit written as words blocks no letter beside it.
    #[test]
    fn abbreviations_and_written_numbers() {
        let s = spell(0);
        assert_eq!(out(&s, "Ab.2 ab. ab AB x"), "ABBR2 ABBR ab A_B_ x");
        assert_eq!(s.rewrite("AB.", |_, _| true), Some(("ABBR".to_string(), vec![[0, 3, 0, 4]])));
        let free = |a: usize, _: usize| a != 1;
        assert_eq!(s.rewrite("B2B B3", free).map(|x| x.0), Some("B_2B_ B3".to_string()));
    }

    /// A sign reads as its word between two words of a line, with a space on both sides, and between capitals.
    #[test]
    fn signs_between_words() {
        let signs: FxHashMap<char, String> = [('&', "and".to_string())].into_iter().collect();
        let s = Spell::new(SpellFile { letters: FxHashMap::default(), signs, words: FxHashMap::default(), longest: 0 });
        let s = s.unwrap();
        for (a, b) in [
            ("Salt & Pepper", "Salt and Pepper"),
            ("5 & 6, A & B & C", "5 and 6, A and B and C"),
            ("Haupt- & Neben-, (A) & (B)", "Haupt- and Neben-, (A) and (B)"),
            ("x\n& a & b\n& c", "x\n& a and b\n& c"),
            ("R&D, AT&T, H&M's", "R-and-D, AT-and-T, H-and-M's"),
        ] {
            assert_eq!(out(&s, a), b);
        }
        for a in [
            "B&Bs",
            "M1&A",
            "FOOD&B",
            "A&&B",
            "Ab&C",
            "A&amp;",
            "a && b",
            "sleep 5 &",
            "sleep 5 & \nx",
            "& Musik",
            "Tom &Jerry",
            "S &amp; P",
            "?a=1&b=2",
            "! & !",
        ] {
            assert_eq!(out(&s, a), a);
        }
        assert_eq!(s.rewrite("ä & b", |_, _| true), Some(("ä and b".to_string(), vec![[3, 4, 3, 6]])));
    }

    /// A word key with a character outside the letters, or a letter in upper case, is refused.
    #[test]
    fn refuses_bad_keys() {
        let f = |l: char, w: &str| SpellFile {
            letters: [(l, "x".to_string())].into_iter().collect(),
            signs: FxHashMap::default(),
            words: [(w.to_string(), "y".to_string())].into_iter().collect(),
            longest: 0,
        };
        assert!(Spell::new(f('a', "a")).is_ok());
        assert!(Spell::new(f('a', "ab")).is_err());
        assert!(Spell::new(f('A', "a")).is_err());
    }
}
