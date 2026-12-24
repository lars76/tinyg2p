//! Run models: the reader of unspaced scripts (the runs section). A run is a stretch of letters that the model can read
//! (scan.rs scan_runs). The map of the section reads a variant as a letter of the model (half-width ｶﾞ, zh 意味著 as
//! 意味着). Other letters and digits form a foreign word, read by another model (Foreign) or left as written. All other
//! text stays as written. stages/run.rs reads a run, stages/output.rs holds the IPA table.

use crate::dist::Dist;
use crate::model::Language;
use crate::model::classes::{APOSTROPHE, Classes, RUN};
use crate::model::load::{PHONES, bounded, finite, refuse, section, text, unknown, varint};
use crate::packed::{MAX, Packed};
use crate::stages::decide::chain::{Chain, ChainFile};
use crate::stages::decide::{Block, BlockFile};
use crate::stages::output::{Table, table_rows};
use crate::stages::rewritten;
use crate::stages::run::Run;
use crate::stages::scan::{LONG, NUMBER, Scan, is_letter, zero_width};
use crate::stages::segment::lattice::{Edges, best_path};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

/// No reading.
pub const NONE: u16 = u16::MAX;
/// Merged into the symbol before it (erhua r).
pub const MERGED: u16 = u16::MAX - 1;
/// The most characters of a unit (a row or a lemma form): a piece holds at least two units of that length.
const MAX_UNIT: usize = LONG / 2;
/// The brackets that open and close a bracketed reading. Any opening one pairs with the first closing one after it.
const GLOSS_OPEN: [char; 2] = ['(', '（'];
const GLOSS_CLOSE: [char; 2] = [')', '）'];
/// The most letters of the bracketed reading of a lone chain character that its readings need not spell.
const GLOSS_LONE: usize = 4;
/// The IPA vowels: a long mark may stand for a letter that reads as one of them in a bracketed reading.
const IPA_VOWELS: &str = "aeiouyɯɨʉəɘɵɜɞɐɛœɶɑɒɔʌɤæøɪʏʊ";
/// The most lemma forms (a reading of a lemma row with a form of its class) a model may make.
const FORMS: usize = 1 << 22;
/// The most characters of a reading of the text codec per character it reads (糎 センチメートル has 7). With PHONES bytes per
/// character a run stays below packed.rs MAX.
pub(crate) const READING: usize = 7;
const _: () = assert!((READING + 1) * LONG * PHONES < MAX);

/// Phone items.
pub(crate) type Items = Box<[Box<str>]>;
/// A word of a run read: its character range, phone items and whether it is bare (stages/run.rs Run::read).
pub type Unit<'a> = (usize, usize, Vec<Cow<'a, str>>, bool);
/// A word of a run with its probability and its other readings with theirs (stages/run.rs Run::spread).
pub type Spread<'a> = (Unit<'a>, f64, Vec<(Vec<Cow<'a, str>>, f64)>);
/// The words of a run read, bare ones left out: letter range in the run and readings (Runs::read_units).
pub type RunUnits = Arc<[(usize, usize, Dist)]>;

/// The runs section of the model file. The run characters and the edge and script kinds are in the classes section.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunsFile {
    /// The cost of a character that is no unit, in steps of cost_scale.
    unknown: f64,
    /// The phone item between two units.
    gap: String,
    /// The unit of every cost in the file.
    cost_scale: f64,
    codec: CodecFile,
    /// The unit table, a row per unit: unit, cost, then the readings joined by | and more columns after a TAB.
    /// - Symbols: a reading has one code per character: "." the default, "r" merged, a tone digit, or a symbol. Empty
    ///   is all defaults. Columns: ~TONES the tone row ("." for none), kN the class.
    /// - Text: a reading is a string, "=" the unit through the fold table, or "!code" (decide/chain.rs decode).
    ///   Columns: %k a lemma row, whose readings may have a share after a colon, ^a,b word starts inside the unit as
    ///   character offsets (a reading has a space per start), < a follower, > a lead (Link). The text holds three
    ///   columns of n lines, one after the other: units, costs, rests. A unit line is one character, whose code point
    ///   less 0x30 is the number of leading characters shared with the unit before, then the others. An empty cost is
    ///   row_cost. So 一下 and 一下儿 are "0一下" and "2儿". A unit has at most MAX_UNIT characters.
    rows: String,
    /// The cost of a row whose cost is empty, in steps of cost_scale.
    row_cost: f64,
    blocks: Vec<BlockFile>,
    /// "@name" of the binary section of the 8-bit weights of all blocks, in file order.
    weights: String,
    ipa: IpaFile,
    /// The variants: one or two letters to the forms that a run may read in their place. Alone a letter reads as its
    /// first form (髙 as 高, ｶﾞ as ガ), inside a row as any (zh 著 has the forms 著着: 著名 stays, 意味著 reads as 意味着).
    #[serde(default)]
    map: FxHashMap<String, String>,
    /// The other models that read foreign words, in order: the first whose ranges hold every character of a word reads
    /// it. Absent: every foreign word stays as written.
    #[serde(default)]
    foreign: Vec<ForeignFile>,
}

/// A model that reads the foreign words of its character ranges (Runs::foreign), by its tag.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForeignFile {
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
    /// Whether every character of w but its hyphens lies in the ranges.
    pub fn holds(&self, w: &str) -> bool {
        w.chars().filter(|&c| c != '-').all(|c| self.ranges.iter().any(|&(a, b)| (a..=b).contains(&c)))
    }
}

/// The codec of the runs section, by its kind.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum CodecFile {
    Symbols {
        /// "@name" of the character table: the number of characters, then per character the code point less the one
        /// before, the cost, the default (its index in char_symbols) and the class, each plus 1 and 0 for none. All are
        /// varints.
        chars: String,
        #[serde(default)]
        char_symbols: String,
        /// The letters a joined character (code r) adds to the stem of the symbol before it: with "r" in zh hua4 and 儿
        /// give huar4. Where that form is missing the joined character reads alone (stages/run.rs merge).
        join: Option<String>,
        /// The neutral mark. A tone row sets it on any symbol, and any mark on a symbol that has it. Absent: a tone row
        /// does nothing.
        neutral: Option<char>,
    },
    Text {
        /// The fold table, [first, last, first target] of equal distance. A unit that is no row reads through it.
        #[serde(default)]
        fold: Vec<(char, char, char)>,
        /// Per class "#k TAB L TAB Lr TAB ...", then its forms "ending TAB reading ending TAB cost".
        #[serde(default)]
        conjugation: String,
        /// The chain path (decide/chain.rs). ja: the kanji.
        chain: Option<Box<ChainFile>>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IpaFile {
    /// "key TAB context TAB items" lines (output.rs module docs).
    table: String,
    /// Text: the characters a key may take from the next unit.
    #[serde(default)]
    cross: String,
}

/// The symbols of the IPA table (symbol codec).
pub struct Symbols {
    pub names: Vec<Box<str>>,
    index: FxHashMap<Box<str>, u16>,
    pub phones: Vec<Box<[Box<str>]>>,
    /// Per symbol the symbol with the same stem and the tone digit d at index d, NONE if there is none.
    tones: Vec<[u16; 10]>,
    /// Per symbol its stem + join + tone (the merged form), NONE if there is none.
    pub merged: Vec<u16>,
    /// The neutral mark (codec neutral), 0 for none.
    pub neutral: u8,
}

/// A row of the unit table: its cost, readings and link.
pub struct Row {
    pub cost: f64,
    pub readings: Readings,
    /// The share of each reading in the training text, where the file has it.
    pub shares: Box<[f64]>,
    pub link: Link,
}

/// How a row joins the unit before it in a split (Rows): a follower (text column <) is a unit only right after a lead
/// (column >).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Free,
    Lead,
    Follower,
}

impl Link {
    /// The moves of a unit of this link between the states of Rows.
    fn moves(self) -> &'static [(usize, usize)] {
        match self {
            Link::Free => &[(0, 0)],
            Link::Lead => &[(0, 0), (0, 1)],
            Link::Follower => &[(1, 0)],
        }
    }
}

/// The readings of a row, by codec.
pub enum Readings {
    /// Per reading a symbol per character, the tone row (per character a tone digit or 0) and the class.
    Symbols {
        sym: Vec<Box<[u16]>>,
        tones: Option<Box<[u8]>>,
        class: u16,
    },
    Text(Vec<Box<str>>),
}

impl Readings {
    /// The number of readings.
    pub fn count(&self) -> usize {
        match self {
            Readings::Symbols { sym, .. } => sym.len(),
            Readings::Text(t) => t.len(),
        }
    }

    /// The class of the unit, NO_CLASS for none.
    pub fn class(&self) -> u16 {
        match self {
            Readings::Symbols { class, .. } => *class,
            Readings::Text(_) => NO_CLASS,
        }
    }
}

pub struct Char {
    cost: Option<f64>,
    pub default: u16,
    pub class: u16,
}

/// The default symbol of the character c in the character table chars, NONE where it has none.
pub(crate) fn default_symbol(chars: &FxHashMap<char, Char>, c: char) -> u16 {
    chars.get(&c).map_or(NONE, |x| x.default)
}

/// No word class.
pub const NO_CLASS: u16 = u16::MAX;

pub struct Runs {
    pub scan: Scan,
    pub rows: FxHashMap<Box<str>, Row>,
    pub codec: Codec,
    pub blocks: Vec<Block>,
    unknown: f64,
    longest: usize,
    pub(crate) gap: String,
    /// The forms of the variants of one letter and of two (RunsFile map).
    map: FxHashMap<char, Box<[char]>>,
    pairs: FxHashMap<(char, char), Box<[char]>>,
    /// The leading parts of the rows that hold a form after the first, on which Runs::respell tries the forms.
    heads: FxHashSet<Box<str>>,
    /// The models that read foreign words (RunsFile foreign).
    pub foreign: Box<[Foreign]>,
}

/// How a run is read: a symbol per character (zh, yue), or a string per unit through the IPA table (ja).
pub enum Codec {
    Symbols(SymbolCodec),
    Text(TextCodec),
}

pub struct SymbolCodec {
    pub syms: Symbols,
    pub chars: FxHashMap<char, Char>,
}

pub struct TextCodec {
    pub fold: Vec<(char, char, char)>,
    /// The IPA table.
    pub table: Table,
    pub chain: Option<Box<Chain>>,
    /// The word starts inside a unit (a row column ^): character offsets, one space per start in each reading.
    pub starts: FxHashMap<Box<str>, Box<[usize]>>,
}

/// The tone digit that ends a symbol name, 0 for none.
pub(crate) fn tone_digit(name: &str) -> u8 {
    name.bytes().last().filter(u8::is_ascii_digit).unwrap_or(0)
}

/// c through the fold table, None outside its ranges.
pub fn fold_char(fold: &[(char, char, char)], c: char) -> Option<char> {
    let &(a, _, m) = fold.iter().find(|&&(a, b, _)| (a..=b).contains(&c))?;
    char::from_u32(m as u32 + c as u32 - a as u32)
}

impl Symbols {
    /// The symbols of an IPA table. A key of one ASCII digit is a mark. A key that ends in a digit is a symbol, and so
    /// is every key when there are no marks. Any other key is a stem and gives one symbol per mark.
    fn new(table: &str, join: Option<&str>, neutral: Option<char>) -> Result<Symbols, String> {
        let neutral = match neutral {
            Some(c) if c.is_ascii_digit() => c as u8,
            Some(_) => return Err("model codec: neutral must be one digit".into()),
            None => 0,
        };
        let rows = table_rows(table)?;
        refuse(rows.iter().any(|r| !r.1.is_empty()), || "model ipa: a context in a symbol table".into())?;
        let digit = |k: &str| k.ends_with(|c: char| c.is_ascii_digit());
        let marks: Vec<(&str, &Items)> =
            rows.iter().filter(|r| r.0.len() == 1 && digit(r.0)).map(|r| (r.0, &r.2)).collect();
        let (mut names, mut phones): (Vec<Box<str>>, Vec<Items>) = (vec![], vec![]);
        for (k, _, items) in rows.iter().filter(|r| !(r.0.len() == 1 && digit(r.0))) {
            if digit(k) || marks.is_empty() {
                names.push((*k).into());
                phones.push(items.clone());
            }
            for &(d, m) in marks.iter().filter(|_| !digit(k)) {
                names.push(format!("{k}{d}").into());
                phones.push(items.iter().chain(m.iter()).cloned().collect());
            }
        }
        refuse(names.len() >= MERGED as usize, || "model ipa: too many symbols".into())?;
        let index: FxHashMap<Box<str>, u16> = names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        refuse(index.len() != names.len(), || "model ipa: a symbol twice".into())?;
        let stem =
            |n: &str| n.strip_suffix(|c: char| c.is_ascii_digit()).map(|s| (s.to_string(), n.as_bytes()[s.len()]));
        let mut tones = vec![[NONE; 10]; names.len()];
        let mut by_stem: FxHashMap<String, [u16; 10]> = FxHashMap::default();
        for (i, n) in names.iter().enumerate() {
            if let Some((s, d)) = stem(n) {
                by_stem.entry(s).or_insert([NONE; 10])[(d - b'0') as usize] = i as u16;
            }
        }
        let mut merged = vec![NONE; names.len()];
        for (i, n) in names.iter().enumerate() {
            if let Some((s, d)) = stem(n) {
                tones[i] = by_stem[&s];
                if let Some(j) = join {
                    merged[i] = by_stem.get(&format!("{s}{j}")).map_or(NONE, |t| t[(d - b'0') as usize]);
                }
            }
        }
        Ok(Symbols { names, index, phones, tones, merged, neutral })
    }

    pub fn id(&self, name: &str) -> Option<u16> {
        self.index.get(name).copied()
    }

    /// The tone digit of symbol s, 0 for none.
    pub fn tone(&self, s: u16) -> u8 {
        match s {
            NONE | MERGED => 0,
            _ => tone_digit(&self.names[s as usize]),
        }
    }

    /// s with the tone digit t, s itself if there is no such symbol.
    pub fn with_tone(&self, s: u16, t: u8) -> u16 {
        match s {
            NONE | MERGED => s,
            _ => Some(self.tones[s as usize][(t - b'0') as usize]).filter(|&x| x != NONE).unwrap_or(s),
        }
    }
}

impl Runs {
    pub fn new(f: RunsFile, binary: &FxHashMap<String, &[u8]>, cl: Arc<Classes>) -> Result<Runs, String> {
        refuse(cl.edge_names.is_empty(), || "model runs: the classes section has no edges".into())?;
        let scale = Some(f.cost_scale).filter(|x| x.is_finite() && *x > 0.0).ok_or("model runs: bad cost_scale")?;
        bounded(&f.gap, "runs gap")?;
        let mut rows: FxHashMap<Box<str>, Row> = FxHashMap::default();
        let mut letters: FxHashSet<char> = FxHashSet::default();
        let table = row_columns(text(&f.rows, binary)?, f.row_cost, scale)?;
        rows.reserve(table.len());
        let ipa = text(&f.ipa.table, binary)?;
        let codec = match f.codec {
            CodecFile::Symbols { chars: at, char_symbols, join, neutral } => {
                let syms = Symbols::new(ipa, join.as_deref(), neutral)?;
                let chars = char_table(section(&at, "runs: chars", binary)?, &char_symbols, &syms, scale)?;
                letters.extend(chars.iter().filter(|x| x.1.default != NONE).map(|x| *x.0));
                for (w, cost, rest) in &table {
                    let row = symbol_row(w, cost * scale, rest, &chars, &syms)?;
                    refuse(rows.insert(w.as_str().into(), row).is_some(), || {
                        format!("model row {w:?}: the unit twice")
                    })?;
                }
                Codec::Symbols(SymbolCodec { syms, chars })
            }
            CodecFile::Text { fold, conjugation, chain } => {
                let chain = chain.map(|f| Chain::new(*f, binary).map(Box::new)).transpose()?;
                let in_runs = |ch: char| cl.is(ch, RUN);
                let starts = text_rows(&table, &conjugation, &fold, chain.as_deref(), in_runs, scale, &mut rows)?;
                letters.extend(fold.iter().flat_map(|&(a, b, _)| a..=b));
                letters.extend(chain.iter().flat_map(|c| c.letters()));
                let table = Table::new(ipa, &f.ipa.cross)?;
                Codec::Text(TextCodec { fold, table, chain, starts })
            }
        };
        let later: FxHashSet<char> = f.map.values().flat_map(|v| v.chars().skip(1)).collect();
        // longest is at most MAX_UNIT, as every row is (row_columns, text_rows).
        let (mut heads, mut longest) = (FxHashSet::default(), 1);
        for w in rows.keys() {
            let (mut n, mut split) = (0, false);
            for c in w.chars() {
                letters.insert(c);
                split |= later.contains(&c);
                n += 1;
            }
            longest = longest.max(n);
            if split {
                heads.extend(w.char_indices().skip(1).map(|(at, _)| Box::from(&w[..at])));
            }
        }
        let (mut map, mut pairs, mut keys) = (FxHashMap::default(), FxHashMap::default(), vec![]);
        for (k, v) in f.map {
            let forms: Box<[char]> = v.chars().collect();
            let Some(&first) = forms.first() else { return Err(format!("model runs map: the key {k:?} has no form")) };
            if letters.contains(&first) {
                keys.push(k.clone());
            }
            let mut cs = k.chars();
            match (cs.next(), cs.next(), cs.next()) {
                (Some(a), None, _) => map.insert(a, forms),
                (Some(a), Some(b), None) => pairs.insert((a, b), forms),
                _ => return Err(format!("model runs map: the key {k:?} is not one or two characters")),
            };
        }
        letters.extend(keys.iter().flat_map(|k| k.chars()));
        let mut foreign = vec![];
        for x in f.foreign {
            refuse(x.tag.is_empty() || foreign.iter().any(|y: &Foreign| *y.tag == x.tag), || {
                format!("model runs foreign: the tag {:?} empty or twice", x.tag)
            })?;
            refuse(x.ranges.is_empty() || x.ranges.iter().any(|&(a, b)| a > b), || {
                format!("model runs foreign {}: no ranges or a range whose first is after its last", x.tag)
            })?;
            let ranges = x.ranges.into();
            foreign.push(Foreign { tag: x.tag.into(), ranges, reader: OnceLock::new() });
        }
        let scan = Scan::new(cl, letters);
        let mut runs = Runs {
            scan,
            rows,
            codec,
            blocks: vec![],
            unknown: Some(f.unknown * scale).filter(|x| x.is_finite()).ok_or("model runs: unknown is no number")?,
            longest,
            gap: f.gap,
            map,
            pairs,
            heads,
            foreign: foreign.into(),
        };
        let wb = section(&f.weights, "runs: weights", binary)?;
        let mut at = 0;
        for b in f.blocks {
            let blk = Block::new(b, wb, &mut at, binary, &runs)?;
            runs.blocks.push(blk);
        }
        refuse(at != wb.len(), || "model runs: more weights than feature rows".into())?;
        Ok(runs)
    }

    /// The symbol codec, None with the text codec.
    pub fn symbols(&self) -> Option<&SymbolCodec> {
        match &self.codec {
            Codec::Symbols(c) => Some(c),
            Codec::Text(_) => None,
        }
    }

    /// The cheapest split of the run cs (lattice.rs best_path over Rows), as character ranges. Every character can be a
    /// unit. offs are the byte offsets of cs and of its end in text.
    pub fn split(&self, cs: &[char], text: &str, offs: &[usize]) -> Vec<(usize, usize)> {
        best_path(&mut Rows { runs: self, cs, text, offs }).map_or_else(Vec::new, |x| x.1)
    }

    /// The bytes of the first unit of the letters that t starts with, 0 where it starts with none.
    pub fn first_unit(&self, t: &str) -> usize {
        let cs: Vec<char> = t.chars().take(LONG).take_while(|&c| self.scan.is_letter(c)).collect();
        let (text, offs) = text_of(&cs);
        self.split(&cs, &text, &offs).first().map_or(0, |x| offs[x.1])
    }

    /// Whether a run key carries the number marks of its written numbers (scan.rs NUMBER), for a block that reads
    /// them (the num atom).
    pub fn number_marks(&self) -> bool {
        self.blocks.iter().any(Block::reads_numbers)
    }

    /// s with its bracketed readings written in, and per reading its bytes in s and in the new text. None if s has
    /// none. A reading replaces itself and the end of the chain characters before it that it spells: 権禰宜（ごんねぎ） as ゴンネギ.
    /// Else it replaces a lone chain character if it is hiragana of at most GLOSS_LONE letters: 厭（いと）わない as いとわない. A
    /// gloss of parts reads as many runs before it: 池江 璃花子（いけえ・りかこ）. The gloss readings of the chain come last. free
    /// tells the bytes that no other pass changed.
    pub fn glosses(&self, s: &str, free: impl Fn(usize, usize) -> bool) -> Option<(String, Vec<[usize; 4]>)> {
        let Codec::Text(t) = &self.codec else { return None };
        let chain = t.chain.as_ref()?;
        let gloss = &chain.gloss;
        if !s.contains(GLOSS_OPEN) {
            return None;
        }
        let same = |x: char, y: char| {
            t.table.item(x).is_some_and(|i| i.starts_with('+'))
                && t.table.item(y).is_some_and(|i| i.chars().count() == 1 && IPA_VOWELS.contains(i))
        };
        let (mut edits, mut last) = (vec![], 0);
        for (o, c) in s.char_indices().filter(|x| GLOSS_OPEN.contains(&x.1)) {
            let rest = &s[o + c.len_utf8()..];
            let skip = |c: char| gloss.skip.contains(&c);
            let gl = &rest[..rest.find(|c| !skip(c) && fold_char(&t.fold, c).is_none()).unwrap_or(rest.len())];
            let Some(e) = rest[gl.len()..].chars().next().filter(|e| GLOSS_CLOSE.contains(e)) else { continue };
            let folded = |x: &str| -> Vec<char> { x.chars().filter_map(|c| fold_char(&t.fold, c)).collect() };
            // a gloss of parts (いけえ・りかこ) after as many runs, each after one skip letter (池江 璃花子)
            let parts: Vec<&str> = gl.split(skip).filter(|p| !p.is_empty()).collect();
            let g = folded(&parts.concat());
            if g.is_empty() {
                continue;
            }
            // the characters before the bracket that the runs may take, with their byte offsets in s
            let near = s[last..o].char_indices().rev().take(parts.len() * (LONG + 2));
            let mut pre: Vec<(usize, char)> = near.map(|(i, c)| (last + i, c)).collect();
            pre.reverse();
            // the run of chain characters right before the bracket: [from, to) in pre
            let run_before = |to: usize| {
                let mut x = to;
                while x > 0 && to - x < LONG && chain.gloss_reads(pre[x - 1].1) {
                    x -= 1;
                }
                x
            };
            let b = run_before(pre.len());
            if b == pre.len() {
                continue;
            }
            let cs: Vec<char> = pre[b..].iter().map(|x| x.1).collect();
            let mut runs = vec![(b, pre.len())];
            while parts.len() > runs.len() {
                let x = runs[0].0;
                if x < 2 || !skip(pre[x - 1].1) || !chain.gloss_reads(pre[x - 2].1) {
                    break;
                }
                runs.insert(0, (run_before(x - 1), x - 1));
            }
            let (text, offs) = text_of(&cs);
            let starts = self.split(&cs, &text, &offs);
            // the gloss as it is for a lone character, before the gloss readings: 沁（し）み入る keeps しみ入る
            let own = gl.chars().count() == g.len() && gl.chars().zip(&g).all(|(c, f)| c != *f);
            let lone = cs.len() == 1 && g.len() <= GLOSS_LONE && own;
            let chars = [false, true].into_iter().find_map(|more| {
                // each part spelled, with the skip letter after its run
                let spelled = runs.iter().zip(&parts).map(|(&(x, y), p)| {
                    let w: Vec<char> = pre[x..y].iter().map(|q| q.1).collect();
                    let mut w = chain.spell(&w, &folded(p), &same, more)?;
                    w.extend(pre.get(y).map(|q| q.1));
                    Some(w)
                });
                if parts.len() > 1
                    && parts.len() == runs.len()
                    && let Some(w) = spelled.collect()
                {
                    return Some((pre[runs[0].0].0, w));
                }
                // the unit starts first, then the other characters (a row 脳梗塞 before 梗塞（こうそく）)
                let rest = (0..cs.len()).filter(|x| !starts.iter().any(|u| u.0 == *x));
                let mut from = starts.iter().map(|u| u.0).chain(rest);
                from.find_map(|x| Some((pre[b + x].0, chain.spell(&cs[x..], &g, &same, more)?)))
                    .or_else(|| (lone && !more).then(|| (pre[b].0, gl.to_string())))
            });
            // else a unit with this reading (今日（きょう）)
            let hit = chars.or_else(|| {
                (0..cs.len()).find_map(|x| {
                    let Readings::Text(all) = &self.rows.get(&text[offs[x]..])?.readings else { return None };
                    let r = all.iter().map(|r| r.replace(' ', "")).find(|r| {
                        r.chars().count() == g.len() && r.chars().zip(&g).all(|(r, &g)| r == g || same(r, g))
                    })?;
                    Some((pre[b + x].0, r))
                })
            });
            let end = o + c.len_utf8() + gl.len() + e.len_utf8();
            if let Some((a, w)) = hit.filter(|x| free(x.0, end)) {
                edits.push((a, end, w));
                last = end;
            }
        }
        (!edits.is_empty()).then(|| rewritten(s, &edits))
    }

    /// The letter offsets where the pieces of the run cs start, then cs.len(). A run over LONG letters is cut after a
    /// unit of one character in the second half of its first LONG letters, else after the last unit that fits, and
    /// never inside a map pair.
    pub fn cuts(&self, cs: &[char]) -> Vec<usize> {
        let (text, offs) = text_of(cs);
        let mut out = vec![0];
        let mut a = 0;
        while cs.len() - a > LONG {
            let spans = self.split(&cs[a..a + LONG], &text, &offs[a..=a + LONG]);
            let limit = LONG - self.longest;
            let cut = spans
                .iter()
                .filter(|s| s.1 - s.0 == 1 && (LONG / 2..=limit).contains(&s.1))
                .map(|s| s.1)
                .max()
                .or_else(|| spans.iter().map(|s| s.1).filter(|&b| b <= limit).max())
                .unwrap_or(limit);
            // a cut inside a map pair (ｶﾞ), as mapped reads the piece from a, moves past it
            let mut i = a;
            while i < a + cut {
                i += if self.pairs.contains_key(&(cs[i], cs[i + 1])) { 2 } else { 1 };
            }
            a = i;
            out.push(a);
        }
        out.push(cs.len());
        out
    }

    /// The words of the run between the marks l and r (stages/run.rs Run::read). nums are the number marks of the key.
    fn units(&self, l: char, run: &str, r: char, nums: &str, n: usize) -> Vec<Spread<'_>> {
        let kind = |c: char| self.scan.kind(c).unwrap_or(0);
        let (cs, at, forms) = self.mapped(run);
        let cs = match &forms {
            Some(f) => self.respell(&cs, f),
            None => cs,
        };
        // The number marks as letter ranges of cs: a letter of the map starts at at[i] of run.
        let off = |c: char| {
            let k = (c as u32 - NUMBER) as usize;
            at.as_ref().map_or(k, |at| at.partition_point(|&x| x < k))
        };
        let marks: Vec<char> = nums.chars().collect();
        let ranges: Vec<(usize, usize)> = marks.as_chunks::<2>().0.iter().map(|&[a, b]| (off(a), off(b))).collect();
        let run = Run::new(self, cs, kind(l), kind(r), &ranges);
        let mut units = match n {
            0 => run.read().into_iter().map(|u| (u, 1.0, vec![])).collect(),
            _ => run.spread(),
        };
        if let Some(at) = at {
            units.iter_mut().for_each(|(u, ..)| (u.0, u.1) = (at[u.0], at[u.1]));
        }
        units
    }

    /// The letters of run through the map, the first form of each. With a map, also where each starts in run, and the
    /// forms of the letters if one has more than one.
    fn mapped(&self, run: &str) -> (Vec<char>, Option<Vec<usize>>, Option<Forms<'_>>) {
        let cs: Vec<char> = run.chars().collect();
        if self.map.is_empty() && self.pairs.is_empty() {
            return (cs, None, None);
        }
        let (mut out, mut at, mut i) = (Vec::with_capacity(cs.len()), Vec::with_capacity(cs.len() + 1), 0);
        let mut forms = Forms { forms: Vec::with_capacity(cs.len()), other: false };
        let mut several = false;
        while i < cs.len() {
            let pair = cs.get(i + 1).and_then(|&d| self.pairs.get(&(cs[i], d)));
            let (f, n) = pair.map_or_else(|| (self.map.get(&cs[i]), 1), |f| (Some(f), 2));
            let c = f.map_or(cs[i], |f| f[0]);
            forms.other |= n == 2 || c != cs[i];
            several |= f.is_some_and(|f| f.len() > 1);
            forms.forms.push(f.map(|f| &**f));
            out.push(c);
            at.push(i);
            i += n;
        }
        at.push(cs.len());
        (out, Some(at), several.then_some(forms))
    }

    /// The letters t respelled with the forms that the cheapest split needs: a unit of two or more letters takes the
    /// cheapest row with one form of each, a lone letter its first form, or its cheapest where another letter of the
    /// run reads as another (Forms other). The first form wins a tie.
    fn respell(&self, t: &[char], forms: &Forms) -> Vec<char> {
        let n = t.len();
        let fs = |p: usize| forms.forms[p].unwrap_or(std::slice::from_ref(&t[p]));
        let mut best = vec![f64::INFINITY; n + 1];
        // per letter where the unit that ends before it starts, and its letters if not those of t
        let mut back: Vec<(usize, Option<Vec<char>>)> = vec![(0, None); n + 1];
        let (text, offs) = text_of(t);
        best[0] = 0.0;
        for i in 0..n {
            let b = best[i];
            if b == f64::INFINITY {
                continue;
            }
            // the strings with a form of each letter from i on that may start a row with a later form (heads)
            let mut heads = vec![String::new()];
            for j in i + 1..=n.min(i + self.longest) {
                let with = |h: &String, f: char| [h.as_str(), f.encode_utf8(&mut [0; 4])].concat();
                let ext: Vec<String> = heads.iter().flat_map(|h| fs(j - 1).iter().map(move |&f| with(h, f))).collect();
                let (u, c) = if j == i + 1 {
                    let mut u = t[i];
                    if forms.other {
                        for &f in fs(i) {
                            if self.letter_cost(f) < self.letter_cost(u) {
                                u = f;
                            }
                        }
                    }
                    (Some(vec![u]), Some(self.letter_cost(u)))
                } else {
                    let (mut u, mut c) = (None, self.rows.get(&text[offs[i]..offs[j]]).map(|r| r.cost));
                    for w in &ext {
                        if let Some(r) = self.rows.get(w.as_str())
                            && c.is_none_or(|c| r.cost < c)
                        {
                            (u, c) = (Some(w), Some(r.cost));
                        }
                    }
                    (u.map(|w| w.chars().collect()), c)
                };
                if let Some(c) = c
                    && b + c < best[j]
                {
                    best[j] = b + c;
                    back[j] = (i, u);
                }
                heads = ext.into_iter().filter(|w| self.heads.contains(w.as_str())).collect();
            }
        }
        let (mut parts, mut j) = (vec![], n);
        while j > 0 {
            let (i, u) = &back[j];
            parts.push(u.as_deref().unwrap_or(&t[*i..j]));
            j = *i;
        }
        parts.into_iter().rev().flatten().copied().collect()
    }

    /// The cost of the letter c as a unit: its row, else its cost in the character table, else the unknown cost.
    fn letter_cost(&self, c: char) -> f64 {
        let mut b = [0; 4];
        if let Some(r) = self.rows.get(&*c.encode_utf8(&mut b)) {
            return r.cost;
        }
        self.symbols().and_then(|s| s.chars.get(&c)?.cost).unwrap_or(self.unknown)
    }

    /// Read the run of cache key key: the phones of its words joined by the gap. A bare word stands as written with no
    /// gap on either side. Each other word goes to unit too, as its letter range and phones. A foreign word is read by
    /// the first model of foreign that holds it. Without a reading it stands as written and goes to no unit.
    fn read_with(&self, key: &str, n: usize, mut unit: impl FnMut(usize, usize, Dist)) -> Packed {
        let (l, run, r, nums) = self.scan.parse_key(key);
        let mut gap = self.scan.joined(l);
        let mut phones: Vec<Cow<str>> = vec![];
        if self.scan.cluster(run).is_none() {
            phones.extend(gap.then_some(Cow::Borrowed(&*self.gap)));
            // An address stays as written.
            let word = run.chars().all(|c| is_letter(c) || c == '-' || self.scan.classes.is(c, APOSTROPHE));
            let other = self.foreign.iter().find(|x| word && x.holds(run)).and_then(|x| x.reader.get());
            match other.map(|x| x.foreign_word(run, n > 0)).filter(|x| !x.0.is_empty()) {
                Some((read, p)) => {
                    phones.extend(read.phones().map(|p| Cow::Owned(p.to_string())));
                    if n > 0 {
                        unit(0, run.chars().count(), Dist(vec![(read, p)]));
                    }
                }
                None => phones.push(Cow::Borrowed(run)),
            }
            return Packed::new(&phones);
        }
        for ((a, b, items, bare), p, others) in self.units(l, run, r, nums, n) {
            if gap && !bare {
                phones.push(Cow::Borrowed(&self.gap));
            }
            gap = !bare;
            let start = phones.len();
            phones.extend(items);
            if !bare && n > 0 {
                let pick = Packed::new(&phones[start..]);
                let mix = others.into_iter().map(|(x, q)| (Packed::new(&x), q));
                unit(a, b, Dist::new(pick.clone(), p, std::iter::once((pick, p)).chain(mix), n));
            }
        }
        Packed::new(&phones)
    }

    /// Read the run of cache key key (read_with).
    pub fn read(&self, key: &str) -> Packed {
        self.read_with(key, 0, |_, _, _| {})
    }

    /// read, and the words that are not bare: their letter ranges in the run and readings.
    pub fn read_units(&self, key: &str, n: usize) -> (Packed, RunUnits) {
        let mut out = vec![];
        let r = self.read_with(key, n, |a, b, d| out.push((a, b, d)));
        (r, out.into())
    }

    /// The units of a run at s[start..end]: their byte ranges in s and readings. A unit spans from its first letter to
    /// the next letter of the run, so a zero-width character is in the span of the unit before it and read drops it as
    /// ipa does.
    pub fn unit_words<'a>(
        &self,
        s: &str,
        start: usize,
        end: usize,
        units: &'a RunUnits,
    ) -> Vec<(usize, usize, &'a Dist)> {
        let at: Vec<usize> =
            s[start..end].char_indices().filter(|x| !zero_width(x.1)).map(|x| start + x.0).chain([end]).collect();
        units.iter().map(|(a, b, p)| (at[*a], at[*b], p)).collect()
    }
}

/// The character table b of the symbol codec (CodecFile chars), its defaults the symbols of char_symbols.
fn char_table(b: &[u8], char_symbols: &str, syms: &Symbols, scale: f64) -> Result<FxHashMap<char, Char>, String> {
    let defaults: Vec<u16> = char_symbols
        .split(' ')
        .filter(|x| !x.is_empty())
        .map(|x| syms.id(x).ok_or_else(|| format!("model char_symbols: unknown symbol {x}")))
        .collect::<Result<_, String>>()?;
    let bad = "model character table: truncated or malformed";
    let mut at = 0;
    let n = varint(b, &mut at).ok_or(bad)? as usize;
    let mut column = || (0..n).map(|_| varint(b, &mut at)).collect::<Option<Vec<u32>>>().ok_or(bad);
    let (deltas, costs, defs, class) = (column()?, column()?, column()?, column()?);
    refuse(at != b.len(), || bad.into())?;
    let (mut chars, mut code) = (FxHashMap::default(), 0u32);
    for i in 0..n {
        code = code.checked_add(deltas[i]).filter(|_| i == 0 || deltas[i] > 0).ok_or(bad)?;
        let ch = char::from_u32(code).ok_or(bad)?;
        let default = match defs[i] {
            0 => NONE,
            d => *defaults.get(d as usize - 1).ok_or(bad)?,
        };
        let cost = (costs[i] > 0).then(|| (costs[i] - 1) as f64 * scale);
        refuse(cost.is_some_and(|x| !x.is_finite()), || format!("model character {ch}: the cost times cost_scale"))?;
        let class = match class[i] {
            0 => NO_CLASS,
            k => u16::try_from(k - 1).ok().filter(|&k| k != NO_CLASS).ok_or(bad)?,
        };
        chars.insert(ch, Char { cost, default, class });
    }
    Ok(chars)
}

/// The rows of the rows text (RunsFile rows): per row its unit, its cost times scale and its rest.
fn row_columns(text: &str, row_cost: f64, scale: f64) -> Result<Vec<(String, f64, &str)>, String> {
    let lines: Vec<&str> = if text.is_empty() { vec![] } else { text.split('\n').collect() };
    refuse(!lines.len().is_multiple_of(3), || "model rows: not three columns of the same length".into())?;
    let n = lines.len() / 3;
    let (mut out, mut unit) = (Vec::with_capacity(n), String::new());
    for k in 0..n {
        let bad = || format!("model rows: the unit line {:?} after {unit:?}", lines[k]);
        let mut cs = lines[k].chars();
        let keep = cs.next().and_then(|c| (c as usize).checked_sub(0x30)).ok_or_else(bad)?;
        let at = unit.char_indices().map(|x| x.0).chain([unit.len()]).nth(keep).ok_or_else(bad)?;
        unit.truncate(at);
        unit.push_str(cs.as_str());
        // A unit no split can use. Checked here, as each row copies the unit before it.
        refuse(unit.chars().count() > MAX_UNIT, || format!("model row {unit:?}: over {MAX_UNIT} characters"))?;
        let cost = match lines[n + k] {
            "" => row_cost,
            c => finite(c).ok_or_else(|| format!("model row {unit:?}: the cost {c:?}"))?,
        };
        refuse(!(cost * scale).is_finite(), || format!("model row {unit:?}: the cost {cost} times cost_scale"))?;
        out.push((unit.clone(), cost, lines[2 * n + k]));
    }
    Ok(out)
}

/// A row of the symbol codec: unit w at cost, rest its rest (RunsFile rows).
fn symbol_row(w: &str, cost: f64, rest: &str, chars: &FxHashMap<char, Char>, syms: &Symbols) -> Result<Row, String> {
    let bad = || format!("model row {w:?}");
    let mut cols = rest.split('\t');
    let wc: Vec<char> = w.chars().collect();
    let default = |c: &char| default_symbol(chars, *c);
    let mut sym = vec![];
    for code in cols.next().unwrap_or("").split('|') {
        if code.is_empty() {
            sym.push(wc.iter().map(default).collect());
            continue;
        }
        let parts: Vec<&str> = code.split(' ').collect();
        refuse(parts.len() != wc.len(), bad)?;
        let mut out = vec![];
        for (c, p) in wc.iter().zip(parts) {
            let d = default(c);
            out.push(match p {
                "." => d,
                "r" => MERGED,
                _ if p.len() == 1 && p.as_bytes()[0].is_ascii_digit() && d != NONE => {
                    let t = syms.with_tone(d, p.as_bytes()[0]);
                    refuse(t == d && syms.tone(d) != p.as_bytes()[0], bad)?;
                    t
                }
                _ => syms.id(p).ok_or_else(bad)?,
            });
        }
        sym.push(out.into());
    }
    let (mut tones, mut class) = (None, NO_CLASS);
    for x in cols {
        if let Some(t) = x.strip_prefix('~') {
            let digit = |y: &str| match y.as_bytes() {
                b"." => Some(0),
                &[d] if d.is_ascii_digit() => Some(d),
                _ => None,
            };
            let row: Vec<u8> = t.split(' ').map(digit).collect::<Option<_>>().ok_or_else(bad)?;
            refuse(row.len() != wc.len(), bad)?;
            tones = Some(row.into());
        } else if let Some(k) = x.strip_prefix('k') {
            class = k.parse().ok().filter(|&k| k != NO_CLASS).ok_or_else(bad)?;
        } else {
            return Err(unknown(&format!("row {w:?}: the column {x:?}")));
        }
    }
    Ok(Row { cost, readings: Readings::Symbols { sym, tones, class }, shares: [].into(), link: Link::Free })
}

/// The rows of the text codec and its word starts. A lemma row (column %k) is expanded into the forms of class k: per
/// reading with share s and per form with cost f, the dictionary form and the reading take the endings of the form,
/// with probability s * exp(-(cost + f)). Equal surfaces add up per reading. A surface that is a row, empty, or has a
/// character outside the runs is not made. Its cost is -ln of the sum, rounded to 1 decimal. It keeps at most 4
/// readings, each of 1% or more.
fn text_rows(
    table: &[(String, f64, &str)],
    conjugation: &str,
    fold: &[(char, char, char)],
    chain: Option<&Chain>,
    in_runs: impl Fn(char) -> bool,
    scale: f64,
    rows: &mut FxHashMap<Box<str>, Row>,
) -> Result<FxHashMap<Box<str>, Box<[usize]>>, String> {
    let folded = |w: &str| -> String { w.chars().map(|c| fold_char(fold, c).unwrap_or(c)).collect() };
    let row = |cost: f64, rs: Vec<(Box<str>, f64)>, link: Link| {
        let sum: f64 = rs.iter().map(|x| x.1).sum();
        let shares = if rs.len() > 1 { rs.iter().map(|x| x.1 / sum).collect() } else { [].into() };
        Row { cost, readings: Readings::Text(rs.into_iter().map(|x| x.0).collect()), shares, link }
    };
    let mut lemmas = vec![];
    let mut starts: FxHashMap<Box<str>, Box<[usize]>> = FxHashMap::default();
    for (w, cost, rest) in table {
        let (w, cost) = (w.as_str(), *cost);
        let bad = || format!("model row {w:?}");
        let cols: Vec<&str> = rest.split('\t').collect();
        let num = |x: &str| finite(x).filter(|x| *x >= 0.0).ok_or_else(bad);
        refuse(w.is_empty() || cols.len() > 3 || cost < 0.0, bad)?;
        let (mut class, mut st, mut link) = (None, vec![], Link::Free);
        for c in &cols[1..] {
            match (c.strip_prefix('%'), c.strip_prefix('^')) {
                _ if *c == "<" && link == Link::Free => link = Link::Follower,
                _ if *c == ">" && link == Link::Free => link = Link::Lead,
                (Some(k), _) if class.is_none() => class = Some(k.parse::<usize>().map_err(|_| bad())?),
                (_, Some(s)) if st.is_empty() => {
                    st = s.split(',').map(|x| x.parse::<usize>().ok()).collect::<Option<_>>().ok_or_else(bad)?;
                    let n = w.chars().count();
                    refuse(st[0] == 0 || st.windows(2).any(|x| x[0] >= x[1]) || st.last() >= Some(&n), bad)?;
                }
                _ if !(["<", ">"].contains(c) || c.starts_with(['%', '^'])) => {
                    return Err(unknown(&format!("row {w:?}: the column {c:?}")));
                }
                _ => return Err(bad()),
            }
        }
        let mut rs = vec![];
        for x in cols[0].split('|') {
            let (r, share) = match x.split_once(':') {
                Some((r, s)) => (r, num(s)?),
                None => (x, 1.0),
            };
            let r = match (r, r.strip_prefix('!')) {
                ("=", _) => folded(w),
                (_, Some(code)) => chain.and_then(|k| k.decode(w, code)).ok_or_else(bad)?,
                _ => r.to_string(),
            };
            if r.chars().count() > READING * w.chars().count() {
                return Err(format!("model row {w:?}: a reading of over {READING} characters per character"));
            }
            refuse(r.matches(' ').count() != st.len(), bad)?;
            rs.push((r, share));
        }
        if !st.is_empty() {
            starts.insert(w.into(), st.into());
        }
        match class {
            Some(_) if link != Link::Free => return Err(format!("model row {w:?}: a lemma row with a link")),
            Some(k) => lemmas.push((w, cost, rs, k)),
            None => {
                let rd = rs.into_iter().map(|(r, s)| (r.into(), s)).collect();
                if rows.insert(w.into(), row(cost * scale, rd, link)).is_some() {
                    return Err(format!("model row {w:?}: the unit twice"));
                }
            }
        }
    }
    // Per class the characters and reading characters the dictionary form loses, and the forms.
    type Class<'a> = (usize, usize, Vec<(&'a str, &'a str, f64)>);
    let mut classes: Vec<Class> = vec![];
    for line in conjugation.lines() {
        let bad = || format!("model conjugation line {line:?}");
        let cols: Vec<&str> = line.split('\t').collect();
        if let Some(k) = cols[0].strip_prefix('#') {
            refuse(k.parse::<usize>().ok() != Some(classes.len()) || cols.len() < 3, bad)?;
            classes.push((cols[1].parse().map_err(|_| bad())?, cols[2].parse().map_err(|_| bad())?, vec![]));
        } else {
            let c = classes.last_mut().filter(|_| cols.len() == 3).ok_or_else(bad)?;
            let cost = finite(cols[2]).ok_or_else(bad)?;
            c.2.push((cols[0], cols[1], cost));
        }
    }
    let mut forms: FxHashMap<String, Vec<(String, f64)>> = FxHashMap::default();
    let mut made = 0;
    for (o, cost, rs, k) in &lemmas {
        let (cut, rcut, fs) = classes.get(*k).ok_or_else(|| format!("model lemma {o}: unknown class {k}"))?;
        let oc: Vec<char> = o.chars().collect();
        let stem: String = oc[..oc.len().saturating_sub(*cut)].iter().collect();
        let st = starts.get(*o).cloned();
        if st.as_ref().is_some_and(|s| s[s.len() - 1] >= oc.len().saturating_sub(*cut)) {
            return Err(format!("model lemma {o}: a word start its forms lose"));
        }
        for (r, share) in rs {
            let rc: Vec<char> = r.chars().collect();
            let rstem: String = rc[..rc.len().saturating_sub(*rcut)].iter().collect();
            made += fs.len();
            refuse(made > FORMS, || format!("model lemma rows: over {FORMS} forms"))?;
            for (e, re, fc) in fs {
                let w = format!("{stem}{e}");
                if w.is_empty() || rows.contains_key(w.as_str()) || !w.chars().all(&in_runs) {
                    continue;
                }
                if w.chars().count() > MAX_UNIT {
                    return Err(format!("model lemma {o}: the form {w}, over {MAX_UNIT} characters"));
                }
                let p = share * libm::exp(-(cost + fc));
                let reading = format!("{rstem}{re}");
                if reading.chars().count() > READING * w.chars().count() {
                    return Err(format!("model lemma {o}: the form {w}, over {READING} characters per character"));
                }
                if let Some(s) = &st
                    && *starts.entry(w.as_str().into()).or_insert_with(|| s.clone()) != *s
                {
                    return Err(format!("model lemma {o}: the form {w} with other word starts"));
                }
                let form = forms.entry(w).or_default();
                match form.iter_mut().find(|x| x.0 == reading) {
                    Some(x) => x.1 += p,
                    None => form.push((reading, p)),
                }
            }
        }
    }
    rows.reserve(forms.len());
    for (w, mut g) in forms {
        let tot = g.iter().fold(0.0, |s, x| s + x.1);
        g.sort_by(|a, b| b.1.total_cmp(&a.1));
        let rd: Vec<(Box<str>, f64)> =
            g.into_iter().filter(|x| x.1 / tot >= 0.01).take(4).map(|x| (x.0.into(), x.1)).collect();
        if !(tot > 0.0 && tot.is_finite()) || rd.is_empty() {
            return Err(format!("model lemma rows: the form {w} has no reading with a probability"));
        }
        let n = starts.get(w.as_str()).map_or(0, |s| s.len());
        if rd.iter().any(|r| r.0.matches(' ').count() != n) {
            return Err(format!("model lemma rows: the form {w}, a reading without its word starts"));
        }
        // The cost rounded to 1 decimal as Python's float(f"{x:.1f}").
        let x = -libm::log(tot);
        let cost = format!("{x:.1}").parse().unwrap_or(x) * scale;
        refuse(!cost.is_finite(), || format!("model lemma rows: the form {w}, its cost times cost_scale"))?;
        rows.insert(w.into(), row(cost, rd, Link::Free));
    }
    Ok(starts)
}

/// The edges of the split of a run cs (lattice.rs Edges): a row at its cost, else a single character at its cost. The
/// states: any split (0), or one whose last unit is a lead row (1). Only from 1 a follower row is a unit.
struct Rows<'a> {
    runs: &'a Runs,
    cs: &'a [char],
    text: &'a str,
    offs: &'a [usize],
}

impl Edges for Rows<'_> {
    fn len(&self) -> usize {
        self.cs.len()
    }

    fn longest(&self) -> usize {
        self.runs.longest
    }

    const END: usize = 0;

    fn edge(&mut self, i: usize, j: usize) -> Option<(f64, &'static [(usize, usize)])> {
        let u = self.runs;
        if let Some(r) = u.rows.get(&self.text[self.offs[i]..self.offs[j]]) {
            return Some((r.cost, r.link.moves()));
        }
        match self.cs[i..j] {
            [c] => Some((u.letter_cost(c), Link::Free.moves())),
            _ => None,
        }
    }
}

/// Per letter of a run the letters it may read as, the first its own (None: only itself), and whether one reads as
/// another.
struct Forms<'a> {
    forms: Vec<Option<&'a [char]>>,
    other: bool,
}

/// The characters cs as text, and the byte offset of each in it, then the text length.
pub fn text_of(cs: &[char]) -> (String, Vec<usize>) {
    let text: String = cs.iter().collect();
    let mut offs: Vec<usize> = text.char_indices().map(|x| x.0).collect();
    offs.push(text.len());
    (text, offs)
}
