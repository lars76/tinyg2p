//! Model file loader: parses a model file (after gunzip) into a Language. Each section is parsed in the file of its
//! runtime type. This file holds the top level and the checks that span sections. Unknown and repeated fields are
//! refused. Not checked: duplicate labels of a letter, two equal keys of a map (the last wins), a chain smoothing below
//! 0, and a transition with an unknown label or letter, which is ignored.

use crate::model::classes::{Classes, ClassesFile, UNIT};
use crate::model::runs::{Codec, Runs, RunsFile};
use crate::model::{At, Ending, Hyphen, Language, LetterName, Marks, Respell, letter_bits};
use crate::packed::{MAX, Packed};
use crate::stages::context::{Context, ContextFile, PairMap};
use crate::stages::guess::crf::{Crf, LetterFile};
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
    /// The spelling facts of the CRF. This field, marks, stress_onsets, letters, transitions and stress_weights are
    /// all six given, or none in a model with runs.
    spelling: Option<Spelling>,
    /// The prosodic marks (model/mod.rs Marks).
    marks: Option<MarksFile>,
    /// Phone clusters, phones joined by dots, that may stand between ˈ and the stressed vowel. They include every
    /// single consonant phone, and are empty in a language without lexical stress.
    stress_onsets: Option<Vec<String>>,
    /// Per letter its labels and weight rows.
    letters: Option<FxHashMap<char, LetterFile>>,
    /// `[a, b, c, w]`: weight w for label a on the previous letter followed by label b on letter c. The first label
    /// of c has no transition weights.
    transitions: Option<Vec<(String, String, char, f64)>>,
    /// `[key, weight]` for the stress keys, in their stored order, which fixes the order of summation.
    stress_weights: Option<Vec<(String, f64)>>,
    /// The reader of runs of an unspaced script (runs.rs RunsFile).
    runs: Option<RunsFile>,
    /// The roles, edge kinds and script kinds of the characters (classes.rs ClassesFile).
    classes: ClassesFile,
    /// The binary sections after the JSON text and its NUL, as [name, byte length] in order. They fill
    /// the rest of the file. A section whose name ends in .txt is UTF-8 text (text).
    #[serde(default)]
    binary: Vec<(String, usize)>,
    /// The binary section of the known words (guess/known.rs).
    known: Option<String>,
    /// The compound segmenter (segment/lattice.rs), absent for a language without one.
    compound: Option<CompoundFile>,
    /// Word to its phones joined by spaces.
    #[serde(default)]
    exceptions: FxHashMap<String, String>,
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
    /// Letter to its value as a Roman numeral (I 1, V 5, X 10). Absent: the model reads no Roman numeral.
    #[serde(default)]
    roman_numerals: FxHashMap<char, u32>,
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

/// The binary section that the string at names ("@name").
pub(crate) fn section<'a>(at: &str, what: &str, binary: &FxHashMap<String, &'a [u8]>) -> Result<&'a [u8], String> {
    let name = at.strip_prefix('@').ok_or_else(|| format!("model {what} must name a binary section"))?;
    binary.get(name).copied().ok_or_else(|| format!("model {what}: no binary section {name}"))
}

/// The text s of the model file, or that of binary section NAME.txt where s is "@NAME.txt", which compresses better.
pub(crate) fn text<'a>(s: &'a str, binary: &FxHashMap<String, &'a [u8]>) -> Result<&'a str, String> {
    if !s.starts_with('@') || !s.ends_with(".txt") {
        return Ok(s);
    }
    std::str::from_utf8(section(s, "text", binary)?).map_err(|e| format!("model binary section {}: {e}", &s[1..]))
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

/// The marks section: the marks in order, the stress mark first, [] for none.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct MarksFile {
    items: Vec<String>,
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

/// Parse the bytes of a model file after gunzip: UTF-8 JSON text, perhaps followed by a NUL and the binary sections.
pub fn file(model: &[u8]) -> Result<Language, String> {
    let (text, tail) = match model.iter().position(|&b| b == 0) {
        Some(i) => (&model[..i], Some(&model[i + 1..])),
        None => (model, None),
    };
    std::str::from_utf8(text)
        .map_err(|e| match model {
            [0x1f, 0x8b, ..] => "model file: gzipped bytes, Reader::new takes them gunzipped".to_string(),
            _ if tail.is_some() => format!("model file: no UTF-8 text before the first NUL ({e})"),
            _ => format!("model file: no UTF-8 text ({e})"),
        })
        .and_then(|t| language(t, tail))
}

/// Parse a whole model file into a Language: the JSON text, and the bytes after its NUL (tail) if it has one.
fn language(text: &str, tail: Option<&[u8]>) -> Result<Language, String> {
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
    let mut binary: FxHashMap<String, &[u8]> = FxHashMap::default();
    let mut f: File = serde_json::from_str(text).map_err(json)?;
    match tail {
        None => refuse(!f.binary.is_empty(), || "model file: binary sections need a NUL after the JSON text".into())?,
        Some(tail) => {
            let mut at = 0usize;
            for (name, n) in &f.binary {
                let end = at.checked_add(*n).filter(|&e| e <= tail.len());
                let end = end.ok_or_else(|| format!("model binary section {name}: truncated"))?;
                if binary.insert(name.clone(), &tail[at..end]).is_some() {
                    return Err(format!("model binary section {name}: twice"));
                }
                at = end;
            }
            if at != tail.len() {
                return Err("model file: the binary sections do not fill the bytes after the JSON text".into());
            }
            if let Some(name) = binary.keys().find(|n| !text.contains(&format!("\"@{n}\""))) {
                return Err(format!("model binary section {name}: no string of the JSON text names it"));
            }
        }
    }
    // A model reads by its runs or by its CRF, never by both.
    let crf = (f.letters.take(), f.transitions.take(), f.stress_weights.take(), f.stress_onsets.take());
    let (letter_files, transition_rows, stress_weights, stress_onsets, spelling, marks) =
        match (crf, f.spelling.take(), f.marks.take()) {
            ((Some(a), Some(b), Some(c), Some(d)), Some(s), Some(m)) if f.runs.is_none() => (a, b, c, d, s, m),
            ((None, None, None, None), None, None) if f.runs.is_some() => Default::default(),
            _ => {
                return Err("model file: a model needs either runs, or letters, transitions, stress_weights, \
                    stress_onsets, spelling and marks"
                    .into());
            }
        };
    if spelling.stress == Stress::Lexical && marks.items.is_empty() {
        return Err("model marks: lexical stress needs the stress mark".into());
    }
    none(f.roman_numerals.iter().find(|x| *x.1 == 0), |(c, _)| format!("model roman_numerals {c}: the value 0"))?;
    let mut roman_numerals: Vec<(char, u32)> = f.roman_numerals.iter().map(|(&c, &v)| (c, v)).collect();
    roman_numerals.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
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
    let classes = std::sync::Arc::new(Classes::new(f.classes, &binary)?);
    let runs = f.runs.take().map(|r| Runs::new(r, &binary, classes.clone()).map(Box::new));
    let runs = runs.transpose()?;
    refuse(roman_numerals.is_empty() && f.numbers.as_ref().is_some_and(|n| n.roman.is_some()), || {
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
    f.exceptions = formed(f.exceptions, form);
    f.clitics = formed(f.clitics, form);
    f.endings = formed(f.endings, form);
    if let Some(h) = f.hyphen.as_mut() {
        h.second_after = h.second_after.iter().map(|w| unjoined(form, w)).collect();
    }
    f.short_words = f.short_words.iter().map(|w| unjoined(form, w)).collect();
    let rules = f.respell.iter_mut().flat_map(|(a, b)| [a, b]);
    rules.chain(&mut f.roman_endings).for_each(|w| *w = unjoined(form, w));
    let keys = letter_files.keys().chain(f.letter_forms.keys()).chain(f.transliteration.keys());
    if let Some(c) = keys.chain(&spelling.vowel_letters).find(|&&c| !form.apply(&c.to_string()).chars().eq([c])) {
        return Err(format!("model letter {c}: not in the normalization form of the spelling section"));
    }
    let crf = Crf::new(letter_files, transition_rows, stress_weights, spelling)?;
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
    none(marks.items.iter().find(|m| !one_phone(m)), |m| format!("model mark {m:?}: empty or not one phone"))?;
    marks.items.iter().try_for_each(|m| bounded(m, "mark"))?;
    let mut seen = FxHashSet::default();
    none(marks.items.iter().find(|m| !seen.insert(m.as_str())), |m| format!("model mark {m:?}: twice"))?;
    let marks = Marks { items: marks.items.into_iter().map(String::into_boxed_str).collect() };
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
    for k in f.exceptions.keys() {
        let d: String = k.chars().filter(|&c| c != '.').collect();
        let vowelless = !crf.spelling.vowel_letter_in(d.chars());
        let chain = k.matches('.').count() > 1 && (vowelless || d.chars().skip(1).any(char::is_uppercase));
        if (chain || k.ends_with('.') && vowelless) && d.chars().count() > 1 {
            least(&mut dotless, d, k, |x| x.matches('.').count());
        }
    }
    let mut caps: FxHashMap<String, String> = FxHashMap::default();
    for k in f.exceptions.keys() {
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
        exceptions: packed_map(f.exceptions)?,
        letter_names,
        clitics: packed_map(f.clitics)?,
        endings,
        hyphen: f.hyphen,
        unstressed: f.unstressed,
        roman_endings: f.roman_endings,
        roman_numerals,
        respell: f.respell.into_iter().map(respell).collect::<Result<_, _>>()?,
        ending_marks: f.ending_marks,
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
        known: Known(f.known.map(|k| section(&k, "known", &binary)).transpose()?.unwrap_or_default().to_vec()),
        compounds: f.compound.map(Compounds::new).transpose()?,
        runs,
        numbers,
        spell: f.spell,
        heteronyms: f.heteronyms.map(|h| Heteronyms::new(h, &binary)).transpose()?,
        classes,
    })
}
