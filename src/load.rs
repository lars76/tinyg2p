//! Model file loader: parses `<L>.model.json.gz` text (after gunzip) into a Language, once per Core. Unknown fields
//! are refused, and so is a file that fails a check in language or context. Not checked: duplicate labels of a
//! letter. A transition with an unknown label or letter is ignored.

use crate::compounds::Compounds;
use crate::context::{Action, Context, Gap, Rule, VOWEL};
use crate::crf::{Crf, Letter, Transition};
use crate::features::{Form, Spelling, Stress, Symbols, name_code};
use crate::text::Packed;
use crate::word::{Ending, Language};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use unicode_script::{Script, UnicodeScript};

/// The top level of the model file. "" is the empty label, onset or string. A field without a comment here is
/// described at the same field of word.rs Language. The words and word keys may be in any normalization form: the
/// loader puts them in the form of the spelling section. A letter key must be in that form.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    spelling: Spelling,
    /// Phone clusters, phones joined by dots, that may stand between ˈ and the stressed vowel. They include
    /// every single consonant phone where the language has lexical stress, and are empty elsewhere.
    stress_onsets: Vec<String>,
    /// Per letter its labels and weight rows.
    letters: FxHashMap<char, LetterFile>,
    /// `[a, b, c, w]`: weight w for label a on the previous letter followed by label b on letter c. The first label
    /// of c has no transition weights.
    transitions: Vec<(String, String, char, f64)>,
    /// `[key, weight]` for the stress keys, in their stored order, which fixes the order of summation.
    stress_weights: Vec<(String, f64)>,
    /// The compound segmenter (compounds.rs), absent for a language without one.
    compound: Option<CompoundFile>,
    /// Word to its phones joined by spaces. The loader drops a ˈ in the phones for a language without lexical stress.
    #[serde(default)]
    exceptions: FxHashMap<String, String>,
    /// Letter to the phones of its name, for the abbreviations that word.rs spell accepts.
    #[serde(default)]
    letter_names: FxHashMap<char, String>,
    /// Clitic to its phones: a proclitic ends in an apostrophe (l'), an enclitic starts with a hyphen (-il). Keys
    /// are lower case. word.rs reads a word with a clitic as the clitic and its host.
    #[serde(default)]
    clitics: FxHashMap<String, String>,
    /// Ending to its forms, each its phones joined by spaces mapped to the last phones of the host it follows. One
    /// form lists none and follows any other host. Keys are lower case. See Language::ending.
    #[serde(default)]
    endings: FxHashMap<String, FxHashMap<String, Vec<String>>>,
    #[serde(default)]
    stress_letter: bool,
    #[serde(default)]
    spell_lone_consonants: bool,
    #[serde(default)]
    spell_close_unstressed: bool,
    #[serde(default)]
    spell_double_after_stress: bool,
    #[serde(default)]
    read_apart: bool,
    #[serde(default)]
    read_apart_listed: bool,
    #[serde(default)]
    roman_endings: Vec<String>,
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
    /// The context rules (context.rs).
    context: Option<ContextFile>,
    #[serde(default)]
    transliteration: FxHashMap<char, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextFile {
    /// Set name to its words, all lower case or a single capital (English I). A member that starts with a hyphen is an ending (-able). The names
    /// VOWEL, BREAK, STOP, START and NUMBER are built in and may not be defined.
    sets: FxHashMap<String, Vec<String>>,
    /// Phone class name to its phones (context.rs Set). A rule names it like a set, and no set shares its name.
    #[serde(default)]
    phones: FxHashMap<String, Vec<String>>,
    initial: InitialFile,
    liaison: FxHashMap<char, String>,
    /// Table name to its words and their forms. The table form holds the words with an own form, the others are for
    /// the rules that name them. No table is named keep.
    tables: FxHashMap<String, FxHashMap<String, String>>,
    /// Onset and coda map name to phone to the phones, joined by spaces, that replace it as the first phone of the
    /// next word or the last phone of the target. No two maps or a map and a form table share a name.
    #[serde(default)]
    onsets: FxHashMap<String, FxHashMap<String, String>>,
    #[serde(default)]
    codas: FxHashMap<String, FxHashMap<String, String>>,
    /// Pair map name to the last phone of the target and the first phone of the next word, joined by a space, to the
    /// phones that replace each, joined by spaces ("t h": ["", "tʰ"]). The next word gets at least one phone.
    #[serde(default)]
    pairs: FxHashMap<String, FxHashMap<String, [String; 2]>>,
    rules: Vec<RuleFile>,
    /// Target and next word, joined by a space. The target word takes its form.
    phrases: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InitialFile {
    /// Words whose onset counts as a vowel (oiseau) or as a consonant (héros) against their first phone.
    #[serde(default)]
    vowel: Vec<String>,
    #[serde(default)]
    consonant: Vec<String>,
}

/// One rule, each condition a list of set names: prev and target any of them, not_prev none, next all, not_next
/// none. gap is "space" (the default) or "hyphen", then is "form" (the default), "keep", the name of a form
/// table to take the form from instead of the table form and liaison, or, for the space gap only, the name of an
/// onset map for the next word, a coda map for the target or a pair map for both.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    #[serde(default)]
    prev: Vec<String>,
    #[serde(default)]
    not_prev: Vec<String>,
    #[serde(default)]
    target: Vec<String>,
    #[serde(default)]
    next: Vec<String>,
    #[serde(default)]
    not_next: Vec<String>,
    gap: Option<String>,
    then: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LetterFile {
    /// The labels this letter may take (its tag dictionary). A label is its phones joined by dots, "" for silent.
    /// The first label is the most frequent and has no weights, the others are scored against it.
    labels: Vec<String>,
    /// Key name to {label: weight}. A label without an entry has weight 0 in that row.
    rows: FxHashMap<String, FxHashMap<String, f64>>,
}

/// The compound section. A field without a comment here is the same as in Compounds.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompoundFile {
    /// `[part, log score]` of the known parts.
    parts: Vec<(String, f64)>,
    /// Letter bigram counts: previous letter to next letter to count. ^ is the word start, $ the word end and the
    /// context * counts any letter. They score unknown parts.
    bigram: FxHashMap<char, FxHashMap<char, i64>>,
    stress_first: bool,
    /// The prior of leaving a word whole.
    p_whole: f64,
    /// The share of unknown parts.
    p_new: f64,
    /// The segmenter runs when the CRF reading has a probability below the gate.
    gate: f64,
    onsets: FxHashSet<String>,
    codas: FxHashSet<String>,
    min_hyphen_part: usize,
    min_new: usize,
    #[serde(default)]
    suffixes: Vec<String>,
}

/// The phones of s, joined by spaces.
fn packed(s: &str) -> Packed {
    Packed::new(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
}

/// Turn the compound section into the log scores of Compounds.
pub(crate) fn compounds(c: CompoundFile) -> Result<Compounds, String> {
    let a = (1.0 - c.p_whole).ln();
    let b = (1.0 - c.p_new).ln();
    let score = c.parts.into_iter().map(|(u, v)| (u.chars().collect(), v + a + b)).collect();
    let totals = c.bigram.iter().map(|(&h, v)| (h, (v.values().sum(), v.len() as i64))).collect();
    let symbols = c.bigram.get(&'*').map(|x| x.len()).ok_or("compound bigram")? as f64 + 1.0;
    Ok(Compounds {
        score,
        onsets: c.onsets.iter().map(|x| x.chars().collect()).collect(),
        codas: c.codas.iter().map(|x| x.chars().collect()).collect(),
        stress_first: c.stress_first,
        min_hyphen_part: c.min_hyphen_part,
        min_new: c.min_new,
        log_whole: c.p_whole.ln(),
        log_new: c.p_new.ln() + a,
        log_gate: c.gate.ln(),
        suffixes: c.suffixes.iter().map(|x| x.chars().collect()).collect(),
        counts: c.bigram,
        totals,
        symbols,
    })
}

/// The map m with its keys in form.
fn formed<V>(m: FxHashMap<String, V>, form: Form) -> FxHashMap<String, V> {
    m.into_iter().map(|(k, v)| (form.apply(&k).into_owned(), v)).collect()
}

/// Turn the context section into set bits, rule masks and phrases (context.rs Rule), or an Err that names the fault.
fn context(mut c: ContextFile, index: &FxHashMap<char, usize>) -> Result<Context, String> {
    let builtin = ["VOWEL", "BREAK", "STOP", "START", "NUMBER"];
    if c.sets.len() + c.phones.len() + usize::from(!c.phrases.is_empty()) > 63 {
        return Err("model context: over 63 sets and phone classes with the phrase bit".into());
    }
    if let Some(k) = c.phones.keys().map(String::as_str).chain(builtin).find(|k| c.sets.contains_key(*k)) {
        return Err(format!("model context set {k}: named like a phone class or a built-in set"));
    }
    if let Some(k) = builtin.iter().find(|k| c.phones.contains_key(**k)) {
        return Err(format!("model context phone class {k}: named like a built-in set"));
    }
    if let Some(p) = c.phrases.iter().find(|p| p.split(' ').count() != 2 || p.split(' ').any(str::is_empty)) {
        return Err(format!("model context phrase {p:?}: not two words"));
    }
    let keys = c.onsets.values().chain(c.codas.values()).flat_map(|m| m.keys());
    if let Some(p) = keys.chain(c.phones.values().flatten()).find(|p| p.is_empty() || p.contains([' ', 'ˈ'])) {
        return Err(format!("model context: {p:?}, a phone map key or class phone, is not one phone"));
    }
    let pairs = c.pairs.values().flat_map(|m| m.iter());
    if let Some((k, _)) =
        pairs.clone().find(|(k, _)| k.split(' ').count() != 2 || k.split(' ').any(|p| p.is_empty() || p.contains('ˈ')))
    {
        return Err(format!("model context pair map key {k:?}: not two phones"));
    }
    if let Some((k, _)) = pairs.clone().find(|(_, [_, b])| b.split_whitespace().next().is_none()) {
        return Err(format!("model context pair map key {k:?}: no phone for the next word"));
    }
    let bit: FxHashMap<&str, u64> = c
        .sets
        .keys()
        .chain(c.phones.keys())
        .enumerate()
        .map(|(i, k)| (k.as_str(), 2 << i))
        .chain([("VOWEL", VOWEL)])
        .collect();
    let words = c
        .sets
        .values()
        .flatten()
        .chain(&c.phrases)
        .chain(&c.initial.vowel)
        .chain(&c.initial.consonant)
        .chain(c.tables.values().flat_map(|t| t.keys()));
    if let Some(w) =
        words.into_iter().find(|w| **w != w.to_lowercase() && !matches!(w.as_bytes(), [b'A'..=b'Z']) || w.is_empty())
    {
        return Err(format!("model context word {w:?}: empty, or not lower case or a single capital"));
    }
    if let Some(k) = c.liaison.keys().find(|k| !index.contains_key(k)) {
        return Err(format!("model context liaison {k}: not a letter of the alphabet"));
    }
    let mut out = Context::default();
    if c.tables.contains_key("keep") {
        return Err("model context: a form table named keep".into());
    }
    let form = c.tables.remove("form").unwrap_or_default();
    let (names, tables): (Vec<String>, Vec<_>) = [("form".into(), form)].into_iter().chain(c.tables).unzip();
    out.tables = tables
        .into_iter()
        .map(|t: FxHashMap<String, String>| t.into_iter().map(|(k, v)| (k, packed(&v))).collect())
        .collect();
    let kinds = |n: &String| [c.onsets.contains_key(n), c.codas.contains_key(n), c.pairs.contains_key(n)];
    if let Some(n) = c
        .onsets
        .keys()
        .chain(c.codas.keys())
        .chain(c.pairs.keys())
        .find(|n| names.contains(n) || *n == "keep" || kinds(n).into_iter().filter(|x| *x).count() > 1)
    {
        return Err(format!("model context phone map {n}: named keep, or like a form table or another map"));
    }
    let maps = |m: FxHashMap<String, FxHashMap<String, String>>| -> (Vec<String>, Vec<_>) {
        m.into_iter().map(|(n, m)| (n, m.into_iter().map(|(p, v)| (p, packed(&v))).collect())).unzip()
    };
    let (onsets, codas, pairs): (_, _, Vec<String>);
    (onsets, out.onsets) = maps(c.onsets);
    (codas, out.codas) = maps(c.codas);
    (pairs, out.pairs) = c
        .pairs
        .into_iter()
        .map(|(n, m)| (n, m.into_iter().map(|(k, [a, b])| (k, (packed(&a), packed(&b)))).collect()))
        .unzip();
    for (k, ps) in &c.phones {
        for p in ps {
            *out.classes.entry(p.clone()).or_default() |= bit[k.as_str()];
        }
    }
    for (k, ws) in &c.sets {
        for w in ws {
            match w.strip_prefix('-') {
                Some(e) => out.endings.push((e.into(), bit[k.as_str()])),
                None => *out.words.entry(w.clone()).or_default() |= bit[k.as_str()],
            }
        }
    }
    let table =
        |x: &str| names.iter().position(|n| n == x).ok_or_else(|| format!("model context: unknown form table {x}"));
    let mask = |names: &[String]| {
        names.iter().try_fold(0, |m, n| {
            bit.get(n.as_str()).map(|b| m | b).ok_or_else(|| format!("model context rule: unknown set {n}"))
        })
    };
    for r in &c.rules {
        let gap = match r.gap.as_deref() {
            None | Some("space") => Gap::Space,
            Some("hyphen") => Gap::Hyphen,
            Some(x) => return Err(format!("model context rule: unknown gap {x}")),
        };
        let then = match r.then.as_deref().unwrap_or("form") {
            "keep" => Action::Keep,
            x => match [&onsets, &codas, &pairs].map(|m| m.iter().position(|n| n == x)) {
                [None, None, None] => Action::Form(table(x)?),
                _ if gap == Gap::Hyphen => return Err(format!("model context rule: phone map {x} in a hyphen rule")),
                [Some(k), _, _] => Action::Onset(k),
                [_, Some(k), _] => Action::Coda(k),
                [_, _, Some(k)] => Action::Pair(k),
            },
        };
        let (end, next): (Vec<String>, Vec<String>) = r.next.iter().cloned().partition(|n| n == "BREAK" || n == "STOP");
        if !end.is_empty() && !(end.len() == 1 && next.is_empty() && r.not_next.is_empty()) {
            return Err("model context rule: BREAK or STOP beside other next or not_next sets".into());
        }
        let built = |x: &str| r.prev.iter().any(|n| n == x);
        let prev: Vec<String> = r.prev.iter().filter(|n| *n != "START" && *n != "NUMBER").cloned().collect();
        let rule = Rule {
            prev_any: mask(&prev)?,
            prev_none: mask(&r.not_prev)?,
            target_any: mask(&r.target)?,
            next_all: mask(&next)?,
            next_none: mask(&r.not_next)?,
            gap,
            start: built("START"),
            number: built("NUMBER"),
            end: !end.is_empty(),
            stop: end.iter().any(|n| n == "STOP"),
            then,
        };
        if gap == Gap::Space {
            if rule.target_any == 0 {
                return Err("model context rule: a space-gap rule needs target sets".into());
            }
            out.gate |= rule.target_any;
        }
        out.rules.push(rule);
    }
    if !c.phrases.is_empty() {
        out.phrase_bit = 2 << (c.sets.len() + c.phones.len());
        out.gate |= out.phrase_bit;
    }
    for p in &c.phrases {
        *out.words.entry(p.split(' ').next().unwrap().into()).or_default() |= out.phrase_bit;
    }
    out.phrases = c.phrases.into_iter().collect();
    out.vowel_initial = c.initial.vowel.into_iter().collect();
    out.consonant_initial = c.initial.consonant.into_iter().collect();
    out.liaison = c.liaison;
    Ok(out)
}

/// Parse a whole model file into a Language.
///
/// Letter weights become one row of (label, weight) pairs per key, keyed by the key code. Transition weights become
/// one dense matrix per (previous letter, letter), with the values the forward pass needs precomputed.
pub fn language(text: &str) -> Result<Language, String> {
    let mut f: File = serde_json::from_str(text).map_err(|e| format!("model file (JSON): {e}"))?;
    // The reader compares these words and keys with words in the model's form (Language::straight), so they are put
    // in it here. A letter cannot change its form, so a letter key must be in it already.
    let form = f.spelling.form;
    f.exceptions = formed(f.exceptions, form);
    f.clitics = formed(f.clitics, form);
    f.endings = formed(f.endings, form);
    f.short_words = f.short_words.iter().map(|w| form.apply(w).into_owned()).collect();
    let respell = f.respell.iter_mut().flat_map(|(a, b)| [a, b]);
    respell.chain(&mut f.roman_endings).for_each(|w| *w = form.apply(w).into_owned());
    if let Some(c) = &mut f.context {
        let words = c.sets.values_mut().flatten().chain(&mut c.phrases).chain(&mut c.initial.vowel);
        words.chain(&mut c.initial.consonant).for_each(|w| *w = form.apply(w).into_owned());
        c.tables = c.tables.drain().map(|(n, t)| (n, formed(t, form))).collect();
    }
    let keys = f.letters.keys().chain(f.letter_names.keys()).chain(f.transliteration.keys());
    if let Some(c) = keys.chain(&f.spelling.vowel_letters).find(|&&c| !form.apply(&c.to_string()).chars().eq([c])) {
        return Err(format!("model letter {c}: not in the normalization form of the spelling section"));
    }
    let (names, files): (Vec<char>, Vec<LetterFile>) = f.letters.into_iter().unzip();
    let index: FxHashMap<char, usize> = names.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let mut symbols = Symbols::default();
    files.iter().flat_map(|l| l.rows.keys()).chain(f.stress_weights.iter().map(|x| &x.0)).for_each(|k| symbols.add(k));
    let (mut letters, mut raw) = (vec![], vec![]);
    for l in files {
        let (mut rows, mut w) = (FxHashMap::default(), vec![]);
        for (k, r) in &l.rows {
            let from = w.len();
            for (a, &v) in r {
                w.push((l.labels.iter().position(|x| x == a).ok_or_else(|| format!("model label {a}"))?, v));
            }
            rows.insert(
                name_code(&symbols, k).ok_or_else(|| format!("model key {k}: too long or unknown head"))?,
                (from, w.len()),
            );
        }
        let labels: Vec<Vec<Box<str>>> =
            l.labels.iter().map(|x| x.split_terminator('.').map(Box::from).collect()).collect();
        let is_vowel = labels.iter().map(|y| y.iter().any(|p| f.spelling.vowel(p))).collect();
        letters.push(Letter { labels, is_vowel, rows, w });
        raw.push(l.labels);
    }
    if let Some(c) = names
        .iter()
        .zip(&letters)
        .find(|(c, l)| f.spelling.vowel_letters.contains(c) && !l.is_vowel.contains(&true))
        .map(|(c, _)| c)
    {
        return Err(format!("model letter {c}: a vowel letter needs a label with a vowel phone"));
    }
    let weights: FxHashMap<(&str, &str, char), f64> =
        f.transitions.iter().map(|(a, b, c, v)| ((&a[..], &b[..], *c), *v)).collect();
    let mut transitions = vec![];
    for a in &raw {
        for (cb, b) in raw.iter().enumerate() {
            let (ka, kb) = (a.len(), b.len());
            let mut score = vec![0.0; ka * kb];
            for x in 0..ka {
                for y in 1..kb {
                    if let Some(&v) = weights.get(&(&a[x][..], &b[y][..], names[cb])) {
                        score[x * kb + y] = v;
                    }
                }
            }
            let max = score.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let exp_score = score.iter().map(|v| (v - max).exp()).collect();
            transitions.push(Transition { score, exp_score, max });
        }
    }
    if let Some(k) = f
        .clitics
        .keys()
        .find(|k| !(k.len() > 1 && (k.ends_with('\'') || k.starts_with('-')) && **k == k.to_lowercase()))
    {
        return Err(format!(
            "model clitic {k}: not lower case, or neither ends in an apostrophe nor starts with a hyphen"
        ));
    }
    if let Some((k, _)) = f
        .endings
        .iter()
        .find(|(k, v)| k.is_empty() || **k != k.to_lowercase() || v.values().filter(|a| a.is_empty()).count() != 1)
    {
        return Err(format!("model ending {k}: empty, not lower case, or not exactly one form for any other host"));
    }
    let mut endings: Vec<Ending> =
        f.endings.into_iter().map(|(k, v)| (k, v.into_iter().map(|(p, a)| (packed(&p), a)).collect())).collect();
    endings.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    let context = f.context.map(|c| context(c, &index)).transpose()?.unwrap_or_default();
    let mark = f.spelling.stress == Stress::Lexical;
    // dotless holds a dotless form of two or more letters, of a key with two or more dots and a capital after its
    // first letter or no vowel letter (zB to z.B., dh to d.h., but not Ko to K.o.), or of a key with one dot at its
    // end and no vowel letter (bzw to bzw., Dr to Dr.).
    let dotless = f
        .exceptions
        .keys()
        .filter_map(|k| {
            let d: String = k.chars().filter(|&c| c != '.').collect();
            let vowelless = !d.chars().flat_map(char::to_lowercase).any(|c| f.spelling.vowel_letters.contains(&c));
            let chain = k.matches('.').count() > 1 && (vowelless || d.chars().skip(1).any(char::is_uppercase));
            ((chain || k.ends_with('.') && vowelless) && d.chars().count() > 1).then(|| (d, k.clone()))
        })
        .collect();
    let chain = |k: &String| k.trim_end_matches('.').contains('.') || k.ends_with('°');
    let capitals = |keys: &mut dyn Iterator<Item = &String>| {
        let mut m: FxHashMap<String, String> = FxHashMap::default();
        for k in keys {
            let rank = |x: &String| (x.chars().filter(|c| c.is_uppercase()).count(), x.clone());
            m.entry(k.to_uppercase())
                .and_modify(|x| {
                    if rank(k) < rank(x) {
                        *x = k.clone()
                    }
                })
                .or_insert_with(|| k.clone());
        }
        m
    };
    let mixed = capitals(&mut f.exceptions.keys().filter(|k| {
        k.chars().all(char::is_alphanumeric)
            && k.chars().any(char::is_lowercase)
            && k.chars().skip(1).any(char::is_uppercase)
    }));
    let scripts = names.iter().map(|c| c.script()).filter(|s| *s != Script::Common).collect();
    Ok(Language {
        chain_keys: f.exceptions.keys().filter(|k| chain(k)).cloned().collect(),
        chain_caps: capitals(&mut f.exceptions.keys().filter(|k| chain(k))),
        dotted_caps: capitals(&mut f.exceptions.keys().filter(|k| k.ends_with('.') && k.matches('.').count() == 1)),
        exceptions: f
            .exceptions
            .into_iter()
            .map(|(k, v)| {
                (k, packed(&v.split_whitespace().filter(|p| mark || *p != "ˈ").collect::<Vec<_>>().join(" ")))
            })
            .collect(),
        letter_names: f
            .letter_names
            .into_iter()
            .map(|(k, v)| (k, v.split_whitespace().map(String::from).collect()))
            .collect(),
        clitics: f.clitics.into_iter().map(|(k, v)| (k, packed(&v))).collect(),
        endings,
        stress_letter: f.stress_letter,
        spell_lone_consonants: f.spell_lone_consonants,
        spell_close_unstressed: f.spell_close_unstressed,
        spell_double_after_stress: f.spell_double_after_stress,
        read_apart: f.read_apart,
        read_apart_listed: f.read_apart_listed,
        roman_endings: f.roman_endings,
        respell: f.respell,
        ending_marks: f.ending_marks,
        joined_endings: f.joined_endings,
        joined_middles: f.joined_middles,
        scripts,
        transliteration: f.transliteration,
        short_words: f.short_words,
        dotless,
        mixed,
        context,
        stress_onsets: f.stress_onsets.iter().map(|x| x.split_terminator('.').map(String::from).collect()).collect(),
        crf: Crf {
            letters,
            index,
            transitions,
            stress: f
                .stress_weights
                .iter()
                .enumerate()
                .map(|(i, (k, v))| {
                    Ok((
                        name_code(&symbols, k).ok_or_else(|| format!("model key {k}: too long or unknown head"))?,
                        (i, *v),
                    ))
                })
                .collect::<Result<_, String>>()?,
            symbols,
            spelling: f.spelling,
        },
        compounds: f.compound.map(compounds).transpose()?,
    })
}
