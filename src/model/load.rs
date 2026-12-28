//! Model file loader: parses a model file (after gunzip) into a Language. Each section is parsed in the file of its
//! runtime type. This file holds the top level and the checks that span sections. Unknown and repeated fields are
//! refused. Not checked: duplicate labels of a letter, two equal keys of a map (the last wins), a chain smoothing below
//! 0, and a transition with an unknown label or letter, which is ignored.

use crate::model::classes::{Classes, ClassesFile, UNIT};
use crate::model::runs::{Codec, Runs, RunsFile};
use crate::model::{
    At, Ending, Foreign, ForeignFile, Hyphen, Language, LetterName, Marks, Respell, STRESS, letter_bits,
};
use crate::packed::{MAX, Packed};
use crate::stages::context::{Context, ContextFile, PairMap};
use crate::stages::guess::crf::{Crf, CrfFile};
use crate::stages::guess::features::{Form, Spelling, Stress};
use crate::stages::guess::known::Known;
use crate::stages::heteronym::{Heteronyms, HeteronymsFile};
use crate::stages::numbers::Numbers;
use crate::stages::scan::{LONG, is_letter, unjoined};
use crate::stages::segment::lattice::{CompoundFile, Compounds};
use crate::stages::spell::Spell;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use unicode_script::{Script, UnicodeScript};

/// The top level of the model file. "" is the empty label, onset or string. A field without a comment is described at
/// the same field of Language. Words may be in any normalization form, a letter key must be in that of the spelling
/// section.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    /// The CRF (guess/crf.rs CrfFile). A model has either this field, spelling and stress_onsets, or runs.
    crf: Option<CrfFile>,
    /// The spelling facts of the CRF.
    spelling: Option<Spelling>,
    /// Phone clusters, phones joined by dots, that may stand between ˈ and the stressed vowel. They include every
    /// single consonant phone, and are empty in a language without lexical stress.
    stress_onsets: Option<Vec<String>>,
    /// The reader of runs of an unspaced script (runs.rs RunsFile).
    runs: Option<RunsFile>,
    /// The other models that read foreign words (Latin words in Mandarin or Korean text), in order: the first whose
    /// ranges hold every character of a word reads it. Absent: every foreign word stays as written.
    #[serde(default)]
    foreign: Vec<ForeignFile>,
    /// The roles, edge kinds and script kinds of the characters (classes.rs ClassesFile).
    classes: ClassesFile,
    /// The filter of the known words (guess/known.rs).
    #[serde(default)]
    known: Part,
    /// The compound segmenter (segment/lattice.rs), absent for a language without one.
    compound: Option<CompoundFile>,
    /// The table of the exceptions: word, phones joined by spaces.
    #[serde(default)]
    exceptions: Part,
    /// Letter to the forms of its name, each its phones joined by spaces (model/mod.rs LetterName).
    #[serde(default)]
    letter_forms: FxHashMap<char, Vec<String>>,
    /// The letters whose name is open: the next name takes its after-open form.
    #[serde(default)]
    open_letters: String,
    /// Clitic to its phones, in lower case: a proclitic ends in an apostrophe (l'), an enclitic starts with a hyphen
    /// (-il).
    #[serde(default)]
    clitics: FxHashMap<String, String>,
    /// Ending to its forms, in lower case: phones joined by spaces, mapped to the last phones of the host. One form
    /// lists none and follows any other host.
    #[serde(default)]
    endings: FxHashMap<String, FxHashMap<String, Vec<String>>>,
    hyphen: Option<Hyphen>,
    #[serde(default)]
    unstressed: FxHashMap<String, String>,
    #[serde(default)]
    roman_endings: Vec<String>,
    #[serde(default)]
    roman_numerals: String,
    #[serde(default)]
    respell: Vec<(String, String)>,
    #[serde(default)]
    ending_marks: Vec<char>,
    #[serde(default)]
    joined_endings: Vec<String>,
    #[serde(default)]
    joined_middles: Vec<String>,
    #[serde(default)]
    short_words: FxHashSet<String>,
    /// The context rules (context.rs ContextFile).
    context: Option<ContextFile>,
    #[serde(default)]
    transliteration: FxHashMap<char, String>,
    /// The number pass (stages/numbers.rs Numbers). Absent: digits stay as written.
    numbers: Option<Numbers>,
    /// The spell pass (stages/spell.rs Spell). Absent: words of other letters stay as written.
    spell: Option<Spell>,
    /// The words whose reading depends on the sentence (stages/heteronym.rs HeteronymsFile). Absent: none.
    heteronyms: Option<HeteronymsFile>,
}

/// The longest phone list of the model file in bytes. A token has at most LONG letters, each with a few such lists, so
/// a reading stays below packed.rs MAX (the assert below).
pub(crate) const PHONES: usize = 1024;
const _: () = assert!(8 * LONG * PHONES < MAX);

/// An Err that names what if the phone list s is longer than PHONES bytes.
pub(crate) fn bounded(s: &str, what: &str) -> Result<(), String> {
    match s.len() {
        n if n > PHONES => Err(format!("model {what}: {n} bytes, over {PHONES}")),
        _ => Ok(()),
    }
}

/// A part of the model file: its offset and its length in Parts.
#[derive(Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct Part(usize, usize);

/// The bytes of the model file after the JSON text and its NUL.
#[derive(Clone, Copy)]
pub(crate) struct Parts<'a>(pub(crate) &'a [u8]);

/// A row of a table (Parts::table): its key and its other columns.
pub(crate) type TableRow<'a, const C: usize> = (Box<str>, [&'a str; C]);

impl<'a> Parts<'a> {
    /// The bytes of the part p of the field what.
    pub(crate) fn bytes(self, p: Part, what: &str) -> Result<&'a [u8], String> {
        let b = self.0.get(p.0..).and_then(|b| b.get(..p.1));
        b.ok_or_else(|| format!("model {what}: the part {p:?} is not in the file"))
    }

    /// The part p as UTF-8 text.
    pub(crate) fn text(self, p: Part, what: &str) -> Result<&'a str, String> {
        std::str::from_utf8(self.bytes(p, what)?).map_err(|e| format!("model {what}: {e}"))
    }

    /// The table in the part p: a text of a line per row and column, column after column. The first column, the keys of
    /// at most longest characters, is front-coded: a line is one character, whose code point less 0x30 is the number of
    /// leading characters shared with the key before, then the others. So 一下 and 一下儿 are "0一下" and "2儿".
    pub(crate) fn table<const C: usize>(
        self,
        p: Part,
        what: &str,
        longest: usize,
    ) -> Result<Vec<TableRow<'a, C>>, String> {
        let text = self.text(p, what)?;
        let lines: Vec<&str> = if text.is_empty() { vec![] } else { text.split('\n').collect() };
        let n = lines.len() / (C + 1);
        refuse(n * (C + 1) != lines.len(), || format!("model {what}: not {} columns of the same length", C + 1))?;
        let (mut out, mut key) = (Vec::with_capacity(n), String::new());
        for (k, line) in lines[..n].iter().enumerate() {
            let bad = || format!("model {what}: the line {line:?} after {key:?}");
            let mut cs = line.chars();
            let keep = cs.next().and_then(|c| (c as usize).checked_sub(0x30)).ok_or_else(bad)?;
            let at = key.char_indices().map(|x| x.0).chain([key.len()]).nth(keep).ok_or_else(bad)?;
            key.truncate(at);
            key.push_str(cs.as_str());
            // Checked here, as each row copies the key before it.
            refuse(key.chars().count() > longest, || format!("model {what} {key:?}: over {longest} characters"))?;
            out.push((key.as_str().into(), std::array::from_fn(|c| lines[(c + 1) * n + k])));
        }
        Ok(out)
    }
}

/// Whether p can be one phone of the model file: not empty and without whitespace.
pub(crate) fn one_phone(p: &str) -> bool {
    !p.is_empty() && !p.contains(char::is_whitespace)
}

/// The phones of s, joined by spaces, at most PHONES bytes.
pub(crate) fn packed(s: &str) -> Result<Packed, String> {
    bounded(s, "reading")?;
    Ok(Packed::new(s.split_whitespace()))
}

/// The map m with its readings packed (packed).
pub(crate) fn packed_map<K: Eq + std::hash::Hash>(m: FxHashMap<K, String>) -> Result<FxHashMap<K, Packed>, String> {
    m.into_iter().map(|(k, v)| Ok((k, packed(&v)?))).collect()
}

/// The unsigned LEB128 number at b[at..], at moved past it. None if b ends first or it does not fit in 32 bits.
pub(crate) fn varint(b: &[u8], at: &mut usize) -> Option<u32> {
    let mut n = 0u32;
    for shift in (0..35).step_by(7) {
        let x = *b.get(*at)?;
        *at += 1;
        if shift == 28 && x & 0x70 != 0 {
            return None;
        }
        n |= ((x & 0x7f) as u32) << shift;
        if x & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

/// The error of an item of the model file that the reader does not know, what giving the item and its name.
pub(crate) fn unknown(what: &str) -> String {
    format!("model {what}: unknown to this reader")
}

/// Err(msg()) if bad, the form of a loader check: `refuse(n > 2, || "model: n above 2".into())?`.
pub(crate) fn refuse(bad: bool, msg: impl FnOnce() -> String) -> Result<(), String> {
    if bad { Err(msg()) } else { Ok(()) }
}

/// Err(msg(x)) if found is Some(x), a loader check that names what it found.
pub(crate) fn none<T>(found: Option<T>, msg: impl FnOnce(T) -> String) -> Result<(), String> {
    found.map_or(Ok(()), |x| Err(msg(x)))
}

/// The number that the text x of a model line writes, None if it is none or not finite.
pub(crate) fn finite(x: &str) -> Option<f64> {
    x.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// A respell rule of the file: "^from", "from$" or "from", and the sequence it is read as. from may not be empty.
fn respell((a, to): (String, String)) -> Result<Respell, String> {
    let (at, from) = match (a.strip_prefix('^'), a.strip_suffix('$')) {
        (Some(from), _) => (At::Start, from),
        (_, Some(from)) => (At::End, from),
        _ => (At::Any, &a[..]),
    };
    let r = Respell { at, from: from.into(), to, letters: letter_bits(from) };
    refuse(r.from.is_empty(), || "model respell: an empty letter sequence".into())?;
    if r.from.starts_with('^') || r.from.ends_with('$') {
        return Err(format!("model respell {}: a second anchor ^ or $", r.from));
    }
    Ok(r)
}

/// The map m with its keys in form, without joiners (scan.rs unjoined).
pub(crate) fn formed<V>(m: FxHashMap<String, V>, form: Form) -> FxHashMap<String, V> {
    m.into_iter().map(|(k, v)| (unjoined(form, &k), v)).collect()
}

/// Put k into m at key, unless m holds a key there with a lower rank, or the same rank and first in code point order.
fn least(m: &mut FxHashMap<String, String>, key: String, k: &String, rank: impl Fn(&str) -> usize) {
    let old = m.entry(key).or_insert_with(|| k.clone());
    if (rank(k), k) < (rank(old), &*old) {
        *old = k.clone();
    }
}

/// Parse the bytes of a model file after gunzip: UTF-8 JSON text, then a NUL and the parts, if a field names one.
pub fn file(model: &[u8]) -> Result<Language, String> {
    let (text, tail) = match model.iter().position(|&b| b == 0) {
        Some(i) => (&model[..i], &model[i + 1..]),
        None => (model, &[][..]),
    };
    std::str::from_utf8(text)
        .map_err(|e| match model {
            [0x1f, 0x8b, ..] => "model file: gzipped bytes, Reader::new takes them gunzipped".to_string(),
            _ if text.len() < model.len() => format!("model file: no UTF-8 text before the first NUL ({e})"),
            _ => format!("model file: no UTF-8 text ({e})"),
        })
        .and_then(|t| language(t, Parts(tail)))
}

/// Parse the JSON text of a model file with its parts into a Language.
fn language(text: &str, parts: Parts) -> Result<Language, String> {
    // serde names an unknown field or enum value in backticks.
    let json = |e: serde_json::Error| {
        let m = e.to_string();
        let item = [("field", "key"), ("variant", "name")].into_iter().find_map(|(k, what)| {
            let name = m.strip_prefix(&format!("unknown {k} `"))?.split('`').next()?;
            Some(format!("{what} `{name}`"))
        });
        match item {
            Some(item) => format!("{} (JSON: {m})", unknown(&item)),
            None => format!("model file (JSON): {m}"),
        }
    };
    // serde reads a File from an array by position too.
    refuse(!text.trim_start().starts_with('{'), || "model file (JSON): the text is no JSON object".into())?;
    let mut f: File = serde_json::from_str(text).map_err(json)?;
    // A model reads by its runs or by its CRF, never by both.
    let (crf, spelling, stress_onsets) = match (f.crf.take(), f.spelling.take(), f.stress_onsets.take()) {
        (Some(c), Some(s), Some(o)) if f.runs.is_none() => (c, s, o),
        (None, None, None) if f.runs.is_some() => Default::default(),
        _ => return Err("model file: a model needs either runs, or crf, spelling and stress_onsets".into()),
    };
    for (name, list) in [("roman_endings", &f.roman_endings), ("joined_endings", &f.joined_endings)] {
        refuse(list.iter().any(String::is_empty), || format!("model {name}: an empty ending"))?;
    }
    // scan joins an ending only at a character that is no letter, and shape drops the character it starts with.
    if let Some(e) = f.joined_endings.iter().find(|e| e.starts_with(is_letter)) {
        return Err(format!("model joined_endings {e}: starts with a letter, not a mark"));
    }
    if let Some(e) = f.joined_middles.iter().find(|e| !f.joined_endings.contains(e)) {
        return Err(format!("model joined_middles {e}: not one of joined_endings"));
    }
    let form = spelling.form;
    let classes = std::sync::Arc::new(Classes::new(f.classes, parts)?);
    let foreign = Foreign::list(f.foreign)?;
    let runs = f.runs.take().map(|r| Runs::new(r, parts, classes.clone(), foreign.clone()).map(Box::new));
    let runs = runs.transpose()?;
    refuse(f.roman_numerals.is_empty() && f.numbers.as_ref().is_some_and(|n| n.roman.is_some()), || {
        "model numbers roman: without roman_numerals".into()
    })?;
    let mut numbers = f.numbers.take();
    let mut signs = numbers.iter().flat_map(|n| n.before.iter().chain(&n.after[..]).chain(&n.after_digit[..]));
    none(signs.find(|x| x.1.is_empty()), |(k, _)| format!("model numbers sign {k}: no template"))?;
    if let (Some(n), Some(r)) = (numbers.as_mut(), runs.as_deref())
        && matches!(r.codec, Codec::Text(_))
    {
        n.add_tails(&r.rows);
    }
    // The reader compares these with words in the model's form without joiners (Language::straight). A letter cannot
    // change its form, so a letter key must be in it already.
    let mut exceptions = FxHashMap::default();
    for (w, [r]) in parts.table(f.exceptions, "exceptions", PHONES)? {
        exceptions.insert(unjoined(form, &w), packed(r)?);
    }
    f.clitics = formed(f.clitics, form);
    f.endings = formed(f.endings, form);
    if let Some(h) = f.hyphen.as_mut() {
        h.second_after = h.second_after.iter().map(|w| unjoined(form, w)).collect();
    }
    f.short_words = f.short_words.iter().map(|w| unjoined(form, w)).collect();
    let rules = f.respell.iter_mut().flat_map(|(a, b)| [a, b]);
    rules.chain(&mut f.roman_endings).for_each(|w| *w = unjoined(form, w));
    let keys = crf.letters.keys().chain(f.letter_forms.keys()).chain(f.transliteration.keys());
    if let Some(c) = keys.chain(&spelling.vowel_letters).find(|&&c| !form.apply(&c.to_string()).chars().eq([c])) {
        return Err(format!("model letter {c}: not in the normalization form of the spelling section"));
    }
    let crf = Crf::new(crf, parts, spelling)?;
    if let Some(k) = f
        .clitics
        .keys()
        .find(|k| !(k.len() > 1 && (k.ends_with('\'') || k.starts_with('-')) && **k == k.to_lowercase()))
    {
        return Err(format!(
            "model clitic {k}: not lower case, or neither ends in an apostrophe nor starts with a hyphen"
        ));
    }
    // A word is cut after its first apostrophe (affix.rs), so a proclitic with a second one never matches.
    if let Some(k) = f.clitics.keys().find(|k| !k.starts_with('-') && k[..k.len() - 1].contains('\'')) {
        return Err(format!("model clitic {k}: an apostrophe inside"));
    }
    if let Some(k) = f.endings.keys().find(|k| k.is_empty() || **k != k.to_lowercase()) {
        return Err(format!("model ending {k}: empty or not lower case"));
    }
    let marks = Marks((crf.spelling.stress == Stress::Lexical).then_some(STRESS));
    let context = f.context.map(|c| Context::new(c, form, &crf.index, &marks)).transpose()?;
    let mut context = context.unwrap_or_default();
    // Each ending becomes its default form and a pair map from the last phone of its host to the form listed for it
    // (Language::ending_form). The default must then be one phone.
    let mut endings = vec![];
    for (key, forms) in f.endings {
        let bad = |why: &str| format!("model ending {key}: {why}");
        let mut any = forms.iter().filter(|(_, after)| after.is_empty());
        let (Some((default, _)), None) = (any.next(), any.next()) else {
            return Err(bad("not exactly one form for any other host"));
        };
        let default = packed(default)?;
        let mut pairs = PairMap::default();
        for (form, after) in &forms {
            for a in after {
                refuse(!one_phone(a), || bad(&format!("the host phone {a:?} is not one phone")))?;
                let [d] = default.phones().collect::<Vec<_>>()[..] else {
                    return Err(bad("forms by host after a default of other than one phone"));
                };
                let row = (packed(a)?, packed(form)?);
                let twice = pairs.entry(a.as_str().into()).or_default().insert(d.into(), row).is_some();
                refuse(twice, || bad(&format!("the host phone {a:?} listed twice")))?;
            }
        }
        endings.push(Ending { key, default, pairs: context.pairs.len() });
        context.pairs.push(pairs);
    }
    endings.sort_by(|a, b| b.key.len().cmp(&a.key.len()).then_with(|| a.key.cmp(&b.key)));
    // dotless: a key with two or more dots, or one at its end, without its dots. It needs two or more letters and no
    // vowel letter (bzw to bzw., dh to d.h.), or two dots and a capital after its first letter (zB to z.B., not Ko to
    // K.o.). Of two keys with one dotless form the one with fewer dots wins, then the first in code point order.
    let mut dotless: FxHashMap<String, String> = FxHashMap::default();
    for k in exceptions.keys() {
        let d: String = k.chars().filter(|&c| c != '.').collect();
        let vowelless = !crf.spelling.vowel_letter_in(d.chars());
        let chain = k.matches('.').count() > 1 && (vowelless || d.chars().skip(1).any(char::is_uppercase));
        if (chain || k.ends_with('.') && vowelless) && d.chars().count() > 1 {
            least(&mut dotless, d, k, |x| x.matches('.').count());
        }
    }
    let mut caps: FxHashMap<String, String> = FxHashMap::default();
    for k in exceptions.keys() {
        let mixed = k.chars().all(char::is_alphanumeric)
            && k.chars().any(char::is_lowercase)
            && k.chars().skip(1).any(char::is_uppercase);
        if mixed || k.contains('.') || k.ends_with(|c| classes.is(c, UNIT)) {
            least(&mut caps, k.to_uppercase(), k, |x| x.chars().filter(|c| c.is_uppercase()).count());
        }
    }
    let scripts = crf.index.keys().map(|c| c.script()).filter(|s| *s != Script::Common).collect();
    let mut letter_names = FxHashMap::default();
    for (c, forms) in f.letter_forms {
        refuse(![1, 2, 4].contains(&forms.len()), || format!("model letter_forms {c}: not 1, 2 or 4 forms"))?;
        forms.iter().try_for_each(|v| bounded(v, &format!("letter_forms {c}")))?;
        let forms = forms.iter().map(|v| v.split_whitespace().map(String::from).collect()).collect();
        letter_names.insert(c, LetterName { forms, open: f.open_letters.contains(c) });
    }
    Ok(Language {
        exceptions,
        letter_names,
        clitics: packed_map(f.clitics)?,
        endings,
        hyphen: f.hyphen,
        unstressed: f.unstressed,
        roman_endings: f.roman_endings,
        roman_numerals: f.roman_numerals,
        respell: f.respell.into_iter().map(respell).collect::<Result<_, _>>()?,
        ending_marks: f.ending_marks,
        joined_marks: f.joined_endings.iter().filter_map(|e| e.parse().ok()).collect(),
        joined_endings: f.joined_endings,
        joined_middles: f.joined_middles,
        scripts,
        transliteration: f.transliteration,
        short_words: f.short_words,
        dotless,
        caps,
        context,
        marks,
        stress_onsets: stress_onsets.iter().map(|x| x.split_terminator('.').map(String::from).collect()).collect(),
        crf,
        known: Known(parts.bytes(f.known, "known")?.to_vec()),
        compounds: f.compound.map(Compounds::new).transpose()?,
        runs,
        foreign,
        numbers,
        spell: f.spell,
        heteronyms: f.heteronyms.map(|h| Heteronyms::new(h, parts)).transpose()?,
        classes,
    })
}
