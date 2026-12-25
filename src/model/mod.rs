//! One loaded model (Language): the data of every stage, parsed from the model file by load.rs.

pub(crate) mod classes;
pub(crate) mod load;
pub(crate) mod rbnf;
pub(crate) mod runs;

use crate::packed::Packed;
use crate::stages::context::Context;
use crate::stages::guess::crf::Crf;
use crate::stages::guess::known::Known;
use crate::stages::heteronym::Heteronyms;
use crate::stages::numbers::Numbers;
use crate::stages::segment::lattice::Compounds;
use crate::stages::spell::Spell;
use classes::Classes;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use std::sync::{Arc, OnceLock};
use unicode_script::Script;

/// An ending of the model file (load.rs File::endings): its key, its reading after any other host, and the pair map in
/// context.pairs that gives its form by the last phone of its host.
pub struct Ending {
    pub key: String,
    pub default: Packed,
    pub pairs: usize,
}

/// The prosodic marks of a model: phones of a reading that are no segments, such as ˈ. The first is the stress mark
/// that join.rs add_stress_mark places. Solid phones are the phones without marks.
#[derive(Default)]
pub struct Marks {
    pub(crate) items: Vec<Box<str>>,
}

impl Marks {
    /// Whether phone p is a mark.
    pub(crate) fn is(&self, p: &str) -> bool {
        self.items.iter().any(|m| &**m == p)
    }

    /// The stress mark, the first item. None without marks.
    pub(crate) fn stress(&self) -> Option<&str> {
        self.items.first().map(|m| &**m)
    }

    /// Whether reading r holds a mark.
    pub(crate) fn marked(&self, r: &Packed) -> bool {
        r.phones().any(|p| self.is(p))
    }

    /// The first solid phone of reading r (last: its last one).
    pub(crate) fn edge<'r>(&self, r: &'r Packed, last: bool) -> Option<&'r str> {
        let mut solid = r.phones().filter(|p| !self.is(p));
        if last { solid.next_back() } else { solid.next() }
    }

    /// Reading r with its first (last: its last) solid phone replaced by the phones to, None if no solid phone is left.
    pub(crate) fn rewrite(&self, r: &Packed, to: &Packed, last: bool) -> Option<Packed> {
        let solid = |p: &str| !self.is(p);
        let i = if last {
            r.phones().count() - 1 - r.phones().rev().position(solid)?
        } else {
            r.phones().position(solid)?
        };
        // A solid phone stays if r has another one or to has one.
        let kept = r.phones().filter(|p| solid(p)).nth(1).is_some() || to.phones().any(solid);
        kept.then(|| Packed::new(r.phones().take(i).chain(to.phones()).chain(r.phones().skip(i + 1))))
    }
}

/// A respell rule: a letter sequence that the guesser reads as another one, at the start of a word or hyphen part, at
/// its end, or anywhere.
pub struct Respell {
    pub at: At,
    pub from: String,
    pub to: String,
    /// The letters of from (letter_bits).
    pub letters: u64,
}

#[derive(Clone, Copy)]
pub enum At {
    Start,
    End,
    Any,
}

/// A bit per letter of w. Letters can share a bit, so a word without all bits of a rule does not hold its letters.
pub(crate) fn letter_bits(w: &str) -> u64 {
    w.chars().fold(0, |m, c| m | 1 << (c as u32 % 64))
}

/// The lower-case word w with rules applied, in order.
pub(crate) fn respelled(rules: &[Respell], mut w: String) -> String {
    let mut held = letter_bits(&w);
    for r in rules {
        if r.letters & !held == 0 {
            w = r.apply(w);
            held = letter_bits(&w);
        }
    }
    w
}

impl Respell {
    /// The lower-case word w with this rule applied, w itself, without a copy, where it does not hold the letters.
    fn apply(&self, w: String) -> String {
        let (from, to) = (self.from.as_str(), self.to.as_str());
        if !w.contains(from) {
            return w;
        }
        let parts = |part: &dyn Fn(&str) -> Option<String>| {
            w.split('-').map(|p| part(p).unwrap_or_else(|| p.to_string())).collect::<Vec<_>>().join("-")
        };
        match self.at {
            At::Start => parts(&|p| Some(format!("{to}{}", p.strip_prefix(from)?))),
            At::End => parts(&|p| Some(format!("{}{to}", p.strip_suffix(from)?))),
            At::Any => w.replace(from, to),
        }
    }
}

/// The forms of a letter's name in a spelled word: 1 for every place, 2 for an inner and the last letter, 4 for the
/// same two, then the two after an open name (PD p i d ˈ d i).
pub struct LetterName {
    pub forms: Vec<Box<[String]>>,
    pub open: bool,
}

impl LetterName {
    pub(crate) fn form(&self, last: bool, after_open: bool) -> &[String] {
        let i = usize::from(last) + 2 * usize::from(after_open);
        &self.forms[if self.forms.len() == 4 { i } else { i % self.forms.len() }]
    }
}

/// How a hyphen word is read by its parts (shape.rs hyphen_parts).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hyphen {
    pub stress: HyphenStress,
    /// First parts, in lower case, after which the second of two parts is stressed (Karl-Heinz, blau-weiß).
    #[serde(default)]
    pub second_after: FxHashSet<String>,
}

/// The part of a hyphen word that keeps its stress: its first part, but the last but one of three or more
/// (Erste-Hilfe-Kurs), its last part, or the part that the CRF stresses in the whole word, but a lone letter at its
/// start (X-Men).
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HyphenStress {
    First,
    Last,
    Whole,
}

/// The entry of a Foreign in the model file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignFile {
    tag: String,
    ranges: Vec<(char, char)>,
}

/// A model that reads the foreign words whose characters all lie in ranges, once Reader::read_foreign gives it.
pub struct Foreign {
    pub tag: Box<str>,
    ranges: Box<[(char, char)]>,
    pub reader: OnceLock<Arc<Language>>,
}

impl Foreign {
    pub(crate) fn list(files: Vec<ForeignFile>) -> Result<Arc<[Foreign]>, String> {
        let mut out: Vec<Foreign> = vec![];
        for x in files {
            if x.tag.is_empty() || out.iter().any(|y| *y.tag == x.tag) {
                return Err(format!("model foreign: the tag {:?} empty or twice", x.tag));
            }
            if x.ranges.is_empty() || x.ranges.iter().any(|&(a, b)| a > b) {
                return Err(format!("model foreign {}: no ranges or a range whose first is after its last", x.tag));
            }
            out.push(Foreign { tag: x.tag.into(), ranges: x.ranges.into(), reader: OnceLock::new() });
        }
        Ok(out.into())
    }

    /// Whether every character of w but its hyphens lies in the ranges.
    pub fn holds(&self, w: &str) -> bool {
        w.chars().filter(|&c| c != '-').all(|c| self.ranges.iter().any(|&(a, b)| (a..=b).contains(&c)))
    }

    /// The model that reads the foreign word w: the first of list that holds it, if it was given.
    pub fn reader<'a>(list: &'a [Foreign], w: &str) -> Option<&'a Language> {
        list.iter().find(|x| x.holds(w))?.reader.get().map(|x| &**x)
    }
}

impl Language {
    /// Whether a model of foreign holds the word w.
    pub(crate) fn foreign_holds(&self, w: &str) -> bool {
        self.foreign.iter().any(|x| x.holds(w))
    }
}

/// One loaded model: the CRF, the optional segmenter and the lookup tables.
pub struct Language {
    pub exceptions: FxHashMap<String, Packed>,
    pub letter_names: FxHashMap<char, LetterName>,
    /// Clitic to its phones (load.rs File::clitics).
    pub clitics: FxHashMap<String, Packed>,
    /// The endings of the model file, longest first (see ending).
    pub endings: Vec<Ending>,
    /// None: a hyphen word is read whole.
    pub hyphen: Option<Hyphen>,
    /// Phone to the one it becomes where its part of a word loses the stress (ɔ to o, dopo-gara).
    pub unstressed: FxHashMap<String, String>,
    /// Endings after a Roman numeral that keep it a numeral (XIXe, Ier).
    pub roman_endings: Vec<String>,
    /// The letters of the Roman numerals that the language reads (IVXL), empty for none (shape.rs roman_value).
    pub roman_numerals: String,
    /// Letter sequences that the guesser reads as another sequence, in file order (ff of Affleck as f).
    pub respell: Vec<Respell>,
    /// Marks after which a run is an ending, not a word (· of inclusive writing).
    pub ending_marks: Vec<char>,
    /// A mark and the ending after it that join a word, the mark dropped (Kolleg*innen, eine:n).
    pub joined_endings: Vec<String>,
    /// The joined endings that also join before lower-case letters (Täter*innenschutz).
    pub joined_middles: Vec<String>,
    /// The Unicode scripts of the alphabet, whose letters the language reads (scan.rs scan).
    pub scripts: FxHashSet<Script>,
    /// Lower-case letter outside the alphabet to the letters it is read as, where NFKD gives none or the wrong ones
    /// (ł to l, č to tsch).
    pub transliteration: FxHashMap<char, String>,
    /// Frequent words of 3 or 4 letters, read as words also in capitals (SEHR, JUST), not spelled.
    pub short_words: FxHashSet<String>,
    /// A dotted exception key without its dots, to that key (zB to z.B.). load.rs language chooses the keys.
    pub dotless: FxHashMap<String, String>,
    /// An exception key in capitals to the key with the fewest capitals, for a line in capitals: keys with a dot (E.G.
    /// to e.g.) or a unit mark at the end (N°), and keys in mixed case (AFD to AfD).
    pub caps: FxHashMap<String, String>,
    pub context: Context,
    pub crf: Crf,
    /// The words whose reading by the CRF is known to be right (stages/guess/known.rs).
    pub known: Known,
    pub compounds: Option<Compounds>,
    pub stress_onsets: FxHashSet<Vec<String>>,
    pub marks: Marks,
    /// The reader of unspaced scripts (runs.rs), in a model with a runs section.
    pub runs: Option<Box<runs::Runs>>,
    /// The models that read foreign words.
    pub foreign: Arc<[Foreign]>,
    /// The number pass (stages/numbers.rs), in a model with a numbers section.
    pub numbers: Option<Numbers>,
    /// The spell pass (stages/spell.rs), in a model with a spell section.
    pub spell: Option<Spell>,
    /// The words whose reading depends on the sentence (stages/heteronym.rs), in a model with a heteronyms section.
    pub heteronyms: Option<Heteronyms>,
    /// The roles, edge kinds and script kinds of the characters (classes.rs), shared with runs.
    pub classes: Arc<Classes>,
}
