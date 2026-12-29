//! Stage 9, context rules: the reading a word takes before its next word (les amis, the apple), or the
//! onset it gives its next word (할 수 hal s͈u). The rules are data (section context). Walk applies them.
//! - Target: the word a rule tests. prev and next stand right before and after it.
//! - Bound: what stands between two words. Chain: the words a rule may bridge, up to a Break or stronger bound.
//! - Set: a named word list, or a phone class, a list of phones that holds next by its first phone and target and prev
//!   by their last one. Bits holds one bit per set of a word.
//! - Form: the reading the target takes when a rule fires. Phrase: two words whose first takes its form before the
//!   rules.

use crate::model::classes::{ACCENT, APOSTROPHE, CLOSE, CLOSE_QUOTE, Classes, OPENING, STOP};
use crate::model::load::{bounded, formed, one_phone, packed, packed_map, refuse};
use crate::model::{Ending, Language, Marks};
use crate::packed::Packed;
use crate::stages::guess::features::Form;
use crate::stages::scan::{Key, Token, breaks, cut_at, gap_after, joiner, number, number_gap, unjoined};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use std::borrow::Cow;

/// The sets a word is in, one bit each.
pub type Bits = u128;

/// The most named sets of a model: the bits of Bits but that of VOWEL.
const MOST_SETS: usize = Bits::BITS as usize - 1;

/// The set bit of a vowel-initial word. Bit k + 1 says the word is in the named set k of the model file.
const VOWEL: Bits = 1;

/// The bound between two neighbouring pieces, weakest first. A rule names the bounds it may fire at as a set (Bounds).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    /// Between a host and its enclitic inside one word (est-il).
    Clitic,
    /// Whitespace with at most one line break, and opening quotes after it (les « experts », clean).
    Space,
    /// A sign right after the word and before whitespace, a comma (Hör auf, sonst). Only after the target word.
    Pause,
    /// A number, another symbol, a word without a reading: the chain of words ends there.
    Break,
    /// . ! ? … ; : a closing bracket or quote, or a blank line (Walk::decide).
    Stop,
    /// The start or end of the text.
    Edge,
}

/// A set of bounds, one bit per Bound.
#[derive(Clone, Copy, Default)]
struct Bounds(u8);

impl Bounds {
    fn of(bounds: &[Bound]) -> Bounds {
        Bounds(bounds.iter().fold(0, |m, &b| m | 1 << b as u8))
    }

    fn has(self, b: Bound) -> bool {
        self.0 & 1 << b as u8 != 0
    }
}

/// What stands before the target: a word across a clean gap with its target bits, a number, or a bound without a word.
#[derive(Clone, Copy)]
pub enum Prev {
    Word(Bits),
    Number,
    At(Bound),
}

/// What a matching rule does: keep the reading, have the target take its form from table k (only k = 0 falls back to
/// the liaison form), or rewrite the last phone of the target and the first of the next word by pair map k (밥 먹어 pam
/// mʌkʌ).
#[derive(Clone, Copy)]
pub enum Action {
    Keep,
    Form(usize),
    Pair(usize),
}

/// One rule: it matches when the bound after the target is in right and every test on the set bits passes.
struct Rule {
    /// The prev word is in one of these (0: no test unless left or number) and in none of prev_none.
    prev_any: Bits,
    prev_none: Bits,
    /// The bounds before the target at which the rule also matches without a prev word: Stop and Edge for START.
    left: Bounds,
    /// NUMBER among the prev sets: also match where a number stands right before it (10:30 am).
    number: bool,
    /// The target word is in one of these (0: no test).
    target_any: Bits,
    /// The next word is in all of these and none of next_none. Both 0 also match where the chain ends.
    next_all: Bits,
    next_none: Bits,
    /// The bounds after the target at which the rule fires: Clitic for gap hyphen, else all others. As the next set
    /// BREAK leaves out Space (De plus, il), PAUSE Space and Break (Hör auf, sonst), STOP keeps Stop and Edge.
    right: Bounds,
    then: Action,
}

/// The context table of one language. Empty for a language without one, and then no rule fires.
#[derive(Default)]
pub struct Context {
    /// Word to the bits of the sets that list it.
    words: FxHashMap<String, Bits>,
    /// Ending to the bits of the sets that list it (a member -able): a longer word with this ending is in them.
    endings: Vec<(String, Bits)>,
    /// Words whose onset counts as a vowel (oiseau) or a consonant (héros), also as the first part of a hyphen word.
    vowel_initial: FxHashSet<String>,
    consonant_initial: FxHashSet<String>,
    /// Last letter to the liaison phone it gives when the reading leaves it silent.
    pub(crate) liaison: FxHashMap<char, String>,
    /// Form tables. Table 0 (form) holds the own forms, which replace the derived one. A word that table k > 0 does not
    /// hold keeps its reading.
    tables: Vec<FxHashMap<String, Packed>>,
    /// The words of ContextFile::shares.
    shares: FxHashMap<String, (Packed, Packed, f64, f64)>,
    /// Pair maps: the last phone of the target, then the first phone of the next word, to the phones that replace each.
    /// The endings of the model file add theirs (load.rs).
    pub(crate) pairs: Vec<PairMap>,
    /// Phone to the set bits of the phone classes that hold it.
    classes: FxHashMap<String, Bits>,
    /// The rules in file order. The first that matches decides.
    rules: Vec<Rule>,
    phrases: FxHashSet<String>,
    /// The set bit of the first words of the phrases, 0 without phrases.
    phrase_bit: Bits,
    /// The bits of the words that some rule between words or phrase can change. Other words never look at their next
    /// word.
    gate: Bits,
}

/// A pair map (Context::pairs), looked up by two phones without a key string.
pub type PairMap = FxHashMap<Box<str>, FxHashMap<Box<str>, (Packed, Packed)>>;

/// The context section of the model file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ContextFile {
    /// Set name to its words, all lower case or a single capital (I). A member -able is an ending, - alone
    /// holds every word with a reading. VOWEL, BREAK, PAUSE, STOP, START and NUMBER are built in and may not be
    /// defined.
    sets: FxHashMap<String, Vec<String>>,
    /// Phone class name to its phones. A rule names it like a set, and no set shares its name.
    #[serde(default)]
    phones: FxHashMap<String, Vec<String>>,
    initial: InitialFile,
    liaison: FxHashMap<char, String>,
    /// Table name to its words and their forms. The table form holds the own forms. No table is named keep.
    tables: FxHashMap<String, FxHashMap<String, String>>,
    /// Word to its own reading, its form in a table, and how often it is read right with the form and without it.
    #[serde(default)]
    shares: FxHashMap<String, (String, String, f64, f64)>,
    /// Pair map name to "last first" phones of target and next word to the phones that replace each ("t h": ["",
    /// "tʰ"]). No map and form table share a name.
    #[serde(default)]
    pairs: FxHashMap<String, FxHashMap<String, [String; 2]>>,
    rules: Vec<RuleFile>,
    /// Target and next word, joined by a space. The target word takes its form.
    phrases: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct InitialFile {
    /// The words of Context::vowel_initial and consonant_initial.
    vowel: Vec<String>,
    consonant: Vec<String>,
}

/// One rule, each condition a list of set names: prev and target any of them, not_prev none, next all, not_next none.
/// gap is "space" (the default) or "hyphen". then is "form" (the default), "keep", or the name of a form table or pair
/// map.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct RuleFile {
    prev: Vec<String>,
    not_prev: Vec<String>,
    target: Vec<String>,
    next: Vec<String>,
    not_next: Vec<String>,
    gap: Option<String>,
    then: Option<String>,
}

impl Context {
    /// The context section with its words in form, as set bits and rule masks, or an Err that names the fault.
    pub(crate) fn new(
        mut c: ContextFile,
        form: Form,
        index: &FxHashMap<char, usize>,
        marks: &Marks,
    ) -> Result<Context, String> {
        let words = c.sets.values_mut().flatten().chain(&mut c.phrases).chain(&mut c.initial.vowel);
        words.chain(&mut c.initial.consonant).for_each(|w| *w = unjoined(form, w));
        c.tables = c.tables.drain().map(|(n, t)| (n, formed(t, form))).collect();
        let builtin = ["VOWEL", "BREAK", "PAUSE", "STOP", "START", "NUMBER"];
        if c.sets.len() + c.phones.len() + usize::from(!c.phrases.is_empty()) > MOST_SETS {
            return Err(format!("model context: over {MOST_SETS} sets and phone classes with the phrase bit"));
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
        if let Some(p) = c.phones.values().flatten().find(|p| !one_phone(p) || marks.is(p)) {
            return Err(format!("model context: {p:?}, a class phone, is not one phone"));
        }
        let pairs = c.pairs.values().flat_map(|m| m.iter());
        if let Some((k, _)) = pairs.clone().find(|(_, [_, b])| b.split_whitespace().next().is_none()) {
            return Err(format!("model context pair map key {k:?}: no phone for the next word"));
        }
        let bit: FxHashMap<&str, Bits> = c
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
        if let Some(w) = words
            .into_iter()
            .find(|w| **w != w.to_lowercase() && !matches!(w.as_bytes(), [b'A'..=b'Z']) || w.is_empty())
        {
            return Err(format!("model context word {w:?}: empty, or not lower case or a single capital"));
        }
        if let Some(k) = c.liaison.keys().find(|k| !index.contains_key(k)) {
            return Err(format!("model context liaison {k}: not a letter of the alphabet"));
        }
        if let Some((k, p)) = c.liaison.iter().find(|x| !one_phone(x.1)) {
            return Err(format!("model context liaison {k}: {p:?} is not one phone"));
        }
        c.liaison.values().try_for_each(|p| bounded(p, "context liaison"))?;
        let mut out = Context::default();
        for (w, (own, other, taken, kept)) in formed(c.shares, form) {
            let odd = [taken, kept].iter().any(|p| !(0.0..=1.0).contains(p));
            refuse(odd, || format!("model context word {w:?}: a share is not from 0 to 1"))?;
            out.shares.insert(w, (packed(&own)?, packed(&other)?, taken, kept));
        }
        refuse(c.tables.contains_key("keep"), || "model context: a form table named keep".into())?;
        let own = c.tables.remove("form").unwrap_or_default();
        let (names, tables): (Vec<String>, Vec<_>) = [("form".into(), own)].into_iter().chain(c.tables).unzip();
        out.tables = tables.into_iter().map(packed_map).collect::<Result<_, _>>()?;
        if let Some(n) = c.pairs.keys().find(|n| names.contains(n) || *n == "keep") {
            return Err(format!("model context pair map {n}: named keep, or like a form table"));
        }
        let mut pairs = vec![];
        for (n, m) in c.pairs {
            pairs.push(n);
            let mut map = PairMap::default();
            for (k, [a, b]) in m {
                let one = |p: &str| one_phone(p) && !marks.is(p);
                let Some((x, y)) = k.split_once(' ').filter(|(x, y)| one(x) && one(y)) else {
                    return Err(format!("model context pair map key {k:?}: not two phones"));
                };
                map.entry(x.into()).or_default().insert(y.into(), (packed(&a)?, packed(&b)?));
            }
            out.pairs.push(map);
        }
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
                None | Some("space") => [Bound::Space, Bound::Pause, Bound::Break, Bound::Stop, Bound::Edge].as_slice(),
                Some("hyphen") => &[Bound::Clitic],
                Some(x) => return Err(format!("model context rule: unknown gap {x}")),
            };
            let then = match r.then.as_deref().unwrap_or("form") {
                "keep" => Action::Keep,
                x => match pairs.iter().position(|n| n == x) {
                    None => Action::Form(table(x)?),
                    Some(k) => Action::Pair(k),
                },
            };
            let (end, next): (Vec<String>, Vec<String>) =
                r.next.iter().cloned().partition(|n| ["BREAK", "PAUSE", "STOP"].contains(&n.as_str()));
            if !end.is_empty() && !(end.len() == 1 && next.is_empty() && r.not_next.is_empty()) {
                return Err("model context rule: BREAK, PAUSE or STOP beside other next or not_next sets".into());
            }
            let built = |x: &str| r.prev.iter().any(|n| n == x);
            let prev: Vec<String> = r.prev.iter().filter(|n| *n != "START" && *n != "NUMBER").cloned().collect();
            // START is a prev at Stop or Edge. BREAK, PAUSE and STOP as the next set keep bounds where the chain ends,
            // so they cannot stand with gap hyphen.
            let ends = match end.first().map(String::as_str) {
                None => gap,
                Some(_) if gap.contains(&Bound::Clitic) => {
                    return Err("model context rule: BREAK, PAUSE or STOP with gap hyphen".into());
                }
                Some("BREAK") => &[Bound::Pause, Bound::Break, Bound::Stop, Bound::Edge],
                Some("PAUSE") => &[Bound::Pause, Bound::Stop, Bound::Edge],
                Some(_) => &[Bound::Stop, Bound::Edge],
            };
            let rule = Rule {
                prev_any: mask(&prev)?,
                prev_none: mask(&r.not_prev)?,
                left: if built("START") { Bounds::of(&[Bound::Stop, Bound::Edge]) } else { Bounds::default() },
                number: built("NUMBER"),
                target_any: mask(&r.target)?,
                next_all: mask(&next)?,
                next_none: mask(&r.not_next)?,
                right: Bounds::of(ends),
                then,
            };
            // A rule between words (not at Clitic) runs in the walk, which holds only the words of the gate.
            if !gap.contains(&Bound::Clitic) {
                refuse(rule.target_any == 0, || "model context rule: a space-gap rule needs target sets".into())?;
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

    /// The action of the first rule that matches. next is None where the chain ends. sound: only the rules that leave
    /// the form of the word.
    pub fn decide(&self, prev: Prev, target: Bits, right: Bound, next: Option<Bits>, sound: bool) -> Option<Action> {
        self.rules
            .iter()
            .find(|r| {
                !(sound && matches!(r.then, Action::Form(_)))
                    && r.right.has(right)
                    && match (prev, r.prev_any == 0 && r.left.0 == 0 && !r.number) {
                        (Prev::Word(p), open) => (open || p & r.prev_any != 0) && p & r.prev_none == 0,
                        (Prev::Number, open) => open || r.number,
                        (Prev::At(b), open) => open || r.left.has(b),
                    }
                    && (r.target_any == 0 || target & r.target_any != 0)
                    && next.map_or(r.next_all == 0 && r.next_none == 0, |n| {
                        n & r.next_all == r.next_all && n & r.next_none == 0
                    })
            })
            .map(|r| r.then)
    }

    /// The row of pair map k for the last solid phone of a and the first solid phone of b, if it has one.
    pub fn pair(&self, k: usize, marks: &Marks, a: &Packed, b: &Packed) -> Option<&(Packed, Packed)> {
        self.pairs[k].get(marks.edge(a, true)?)?.get(marks.edge(b, false)?)
    }
}

impl Language {
    /// The lower-cased word of a cache key without the apostrophes and hyphens at its edges, not transliterated (où,
    /// ou).
    fn lower_key(&self, key: &str) -> String {
        let mut word = self.straight(Key::new(key, &self.classes).word);
        let edge = ['-', '\''];
        word.truncate(word.trim_end_matches(edge).len());
        word.drain(..word.len() - word.trim_start_matches(edge).len());
        // A single ASCII capital stays: it is an initial (M Harris). An accented one is a word (À). No copy without
        // need.
        let initial = word.len() == 1 && word.as_bytes()[0].is_ascii_uppercase();
        if initial || word.chars().all(|c| c.to_lowercase().eq([c])) { word } else { word.to_lowercase() }
    }

    /// Whether target and next are a phrase, or the last hyphen part of target and next are one and table 0 holds that
    /// part (vingt-neuf ans as neuf ans).
    pub fn phrase(&self, target: &str, next: &str) -> bool {
        let (l, n) = (self.lower_key(target), self.lower_key(next));
        let listed = |l: &str| self.context.phrases.contains(&format!("{l} {n}"));
        listed(&l)
            || l.rsplit_once('-').is_some_and(|(_, part)| {
                self.context.tables.first().is_some_and(|t| t.contains_key(part)) && listed(part)
            })
    }

    /// The host of lower-cased word w without its proclitic (qu'un gives un), else w.
    fn host<'w>(&self, w: &'w str) -> &'w str {
        match w.find('\'') {
            Some(i) if self.clitics.contains_key(&w[..=i]) => &w[i + 1..],
            _ => w,
        }
    }

    /// The set bits of the word with cache key key and reading r, as (target, next). The target bits have the phone
    /// classes of its last phone, the next bits those of its first. A word without a reading, or with one from another
    /// model, has none: the rules hold for the words of this model.
    pub fn bits(&self, key: &str, r: &Packed) -> (Bits, Bits) {
        let c = &self.context;
        if r.is_empty() || self.foreign_model(key).is_some() {
            return (0, 0);
        }
        // As the letters before the mark for the word before, as those after it for the next word (할 ‘것’이라며).
        if let Some((before, _, after)) = self.at_mark(key) {
            return (self.bits(after, r).0, self.bits(before, r).1);
        }
        let w = self.lower_key(key);
        let host = self.host(&w);
        let mut b = c.words.get(&w).copied().unwrap_or(0);
        b |= c.endings.iter().filter(|(e, _)| w.len() > e.len() && w.ends_with(e.as_str())).fold(0, |m, (_, x)| m | x);
        let first = w.split('-').next().unwrap_or(&w);
        let listed = |s: &FxHashSet<String>| s.contains(&w) || s.contains(first);
        // VOWEL: the word or its first hyphen part is in vowel_initial, or r starts with a vowel and neither is in
        // consonant_initial.
        let (head, tail) = (self.marks.edge(r, false), self.marks.edge(r, true));
        let class = |p: Option<&str>| p.and_then(|p| c.classes.get(p)).copied().unwrap_or(0);
        let onset = head.is_some_and(|p| self.crf.spelling.vowel(p));
        if listed(&c.vowel_initial) || onset && !listed(&c.consonant_initial) {
            b |= VOWEL;
        }
        // The target role adds the sets of the host after a proclitic (qu'ils links like ils) and the phrase bit of the
        // last hyphen part if table 0 holds it.
        let part = w
            .rsplit_once('-')
            .filter(|(_, p)| c.tables.first().is_some_and(|t| t.contains_key(*p)))
            .map_or(0, |(_, p)| c.words.get(p).copied().unwrap_or(0) & c.phrase_bit);
        (b | c.words.get(host).copied().unwrap_or(0) | part | class(tail), b | class(head))
    }

    /// The form of the word with cache key key and reading r in form table k (Action::Form), None if it keeps
    /// its own reading.
    pub fn take(&self, key: &str, r: &Packed, k: usize) -> Option<Packed> {
        let c = &self.context;
        let table = &c.tables[k];
        let w = self.lower_key(key);
        if let Some(f) = table.get(&w) {
            return Some(f.clone());
        }
        // The host after a proclitic: l'ancien is l and the form of ancien.
        let host = self.host(&w);
        if let Some(f) = table.get(host) {
            let clitic = &self.clitics[&w[..w.len() - host.len()]];
            return Some(Packed::new(clitic.phones().chain(f.phones())));
        }
        // The last part of a hyphen word whose reading ends in that of the part: vingt-six is vɛ̃t and the form siz.
        if let Some((_, part)) = w.rsplit_once('-')
            && let Some(f) = table.get(part)
        {
            let (own, alone): (Vec<&str>, _) = (r.phones().collect(), self.word(part));
            let alone: Vec<&str> = alone.phones().collect();
            if own.len() > alone.len() && own.ends_with(&alone) {
                return Some(Packed::new(own[..own.len() - alone.len()].iter().copied().chain(f.phones())));
            }
        }
        if k > 0 {
            return None;
        }
        // Table 0 only: the liaison phone of the last letter is appended when that letter is silent, which it is when r
        // does not end like its first label with phones (les, pensent, but not ours).
        let last = w.chars().next_back()?;
        let (phone, &i) = (c.liaison.get(&last)?, self.crf.index.get(&last)?);
        let end = self.marks.edge(r, true);
        let main = self.crf.letters[i].labels.iter().find_map(|y| y.last()).map(|p| &**p);
        (end != main).then(|| Packed::new(r.phones().chain([phone.as_str()])))
    }

    /// How often the word with cache key key and own reading own is read right where the rules give r, and its other
    /// reading. None without shares, or with another own reading (AS by letters). A neighbour can change r at its ends,
    /// so the nearer of the two readings counts. A clitic before the host (n'as) stays in both.
    pub(crate) fn share(&self, key: &str, own: &Packed, r: &Packed) -> Option<(f64, Packed)> {
        let w = self.lower_key(key);
        let (plain, form, taken, kept) = self.context.shares.get(self.host(&w))?;
        let clitic = own.phones().count().checked_sub(plain.phones().count())?;
        let [plain, form] = [plain, form].map(|x| Packed::new(own.phones().take(clitic).chain(x.phones())));
        let near = |x: &Packed| (x.ipa() == r.ipa(), x.phones().zip(r.phones()).filter(|(a, b)| a == b).count());
        let same = plain.ipa() == own.ipa() && (clitic == 0) == (self.host(&w) == w);
        let pair = if near(&form) > near(&plain) { (*taken, plain) } else { (*kept, form) };
        same.then_some(pair)
    }

    /// The reading of ending e after the reading host: the form for its last solid phone (Bush's ʃ ɪz), else the
    /// default (Putin's z). None if host has no solid phone.
    pub(crate) fn ending_form<'a>(&'a self, e: &'a Ending, host: &Packed) -> Option<&'a Packed> {
        self.marks.edge(host, true)?;
        Some(self.context.pair(e.pairs, &self.marks, host, &e.default).map_or(&e.default, |p| &p.1))
    }

    /// The reading of an ending written apart from its host (Lockheed 's), whose cache key is key, after the reading
    /// prev. None for any other key.
    fn detached(&self, key: &str, prev: &Packed) -> Option<&Packed> {
        let k = Key::new(key, &self.classes);
        if !k.lead.starts_with(|c: char| self.classes.is(c, APOSTROPHE | ACCENT)) || k.dotted.len() > 1 {
            return None;
        }
        let key = self.straight(&k.text[..k.lead.len() + k.word.len()]).to_lowercase();
        let e = self.endings.iter().find(|e| e.key == key)?;
        self.ending_form(e, prev)
    }
}

/// Whether a context rule bridges the text between two words: whitespace with at most one line break, joiners, and
/// opening quotes after the whitespace (les « experts »).
fn clean(gap: &str, cl: &Classes) -> bool {
    let opening = |c: char| cl.is(c, OPENING);
    !gap.starts_with(opening) && gap.chars().all(|c| c.is_whitespace() || opening(c) || joiner(c)) && breaks(gap) <= 1
}

/// A word the walk holds back until its next word is known. prev is the end byte and target bits of the word before it,
/// onset the first phone that word gives it (Action::Pair).
#[derive(Clone)]
pub struct Held<'a> {
    pub k: usize,
    pub start: usize,
    pub end: usize,
    pub(crate) key: &'a str,
    pub r: &'a Packed,
    target: Bits,
    prev: Option<(usize, Bits)>,
    onset: Option<Packed>,
}

/// The walk over the words of a text. Only a word with a bit of the gate, or with a new onset, is held back until its
/// next word is known, because only such a word can change.
#[derive(Clone)]
pub struct Walk<'a> {
    lang: &'a Language,
    /// The end byte and target bits of the last pushed word, bits 0 if it has no reading, None before the first word.
    last: Option<(usize, Bits)>,
    held: Option<Held<'a>>,
    /// The ends of the written numbers of the text, in order. A word right after one has the number as prev (NUMBER).
    numbers: &'a [usize],
}

impl<'a> Walk<'a> {
    pub fn new(lang: &'a Language, numbers: &'a [usize]) -> Self {
        Walk { lang, last: None, held: None, numbers }
    }

    /// Push the next word of s: the caller's index k, bytes start..end, key, reading r and bits. Return the word held
    /// before it with its reading in context (None: its own), and whether the pushed word is held now.
    #[inline]
    pub fn push(
        &mut self,
        s: &str,
        k: usize,
        (start, end): (usize, usize),
        key: &'a str,
        r: &'a Packed,
        (target, next): (Bits, Bits),
    ) -> (Option<(Held<'a>, Option<Packed>)>, bool) {
        // The held word sees the pushed word only across a clean gap, else its chain ends. The bits of a word follow
        // the reading it takes (a one-phone word with a new onset has a new last phone).
        let cl = &*self.lang.classes;
        let (out, onset) = match self.held.take() {
            Some(h) => {
                let (reading, onset) = self.take(
                    s,
                    &h,
                    (!r.is_empty() && clean(&gap_after(&s[..start], h.end), cl)).then_some((key, next, r)),
                );
                if let Some(x) = &reading {
                    self.last = Some((h.end, self.lang.bits(h.key, x).0));
                }
                (Some((h, reading)), onset)
            }
            None => (None, None),
        };
        let target = match onset.as_ref().and_then(|to| self.lang.marks.rewrite(r, to, false)) {
            Some(x) => self.lang.bits(key, &x).0,
            None => target,
        };
        let hold = target & self.lang.context.gate != 0 || onset.is_some();
        if hold {
            self.held = Some(Held { k, start, end, key, r, target, prev: self.last, onset });
        }
        self.last = Some((end, target));
        (out, hold)
    }

    /// The reading of the held word h before the next word, or where the chain ends (None): its form, then its onset,
    /// then its pair map. Also the first phone that h gives the next word. The rules are asked again for the pair map
    /// after a form, which has a new last phone (성적 부진 with p͈).
    fn take(&self, s: &str, h: &Held<'a>, next: Option<(&str, Bits, &Packed)>) -> (Option<Packed>, Option<Packed>) {
        let (c, marks) = (&self.lang.context, &self.lang.marks);
        let after = next.map(|(key, bits, _)| (key, bits));
        let mut action = self.decide(s, h, after, h.target, false);
        let mut reading = match action {
            Some(Action::Form(f)) => self.lang.take(h.key, h.r, f),
            Some(Action::Keep | Action::Pair(_)) | None => None,
        };
        if let Some(to) = &h.onset {
            reading = marks.rewrite(reading.as_ref().unwrap_or(h.r), to, false).or(reading);
        }
        // The new last phone of h and first phone of the next word. A pair that would leave h no phone does not apply.
        let r = reading.as_ref().unwrap_or(h.r);
        if !c.pairs.is_empty() && matches!(action, Some(Action::Form(_))) {
            action = self.decide(s, h, after, self.lang.bits(h.key, r).0, true);
        }
        let pair = match (action, next) {
            (Some(Action::Pair(m)), Some((_, _, n))) => c.pair(m, marks, r, n),
            _ => None,
        };
        match pair.and_then(|(x, y)| Some((marks.rewrite(r, x, true)?, y))) {
            // A pair that leaves the first phone of the next word leaves that word as it is.
            Some((x, y)) => {
                let same = next.is_some_and(|(_, _, n)| y.phones().eq(marks.edge(n, false)));
                (Some(x), (!same).then(|| y.clone()))
            }
            None => (reading, None),
        }
    }

    /// The action of the first rule that matches the held word h with the bits target (Context::decide), a phrase first
    /// (Language::phrase).
    fn decide(&self, s: &str, h: &Held<'a>, next: Option<(&str, Bits)>, target: Bits, sound: bool) -> Option<Action> {
        // prev is a number that the pass wrote right before, else the word before across a clean gap, else another
        // number right before, else the bound: Edge at the start of the text, Stop at a blank line, cut_at or a stop
        // (not before a lower-case word: U.S. that), else Break.
        let cl = &*self.lang.classes;
        let stop = |c: char| cl.is(c, STOP);
        // The text between the two words, without HTML tags.
        let gap = h.prev.map_or(Cow::Borrowed(""), |(e, _)| gap_after(&s[..h.start], e));
        let prev = match h.prev {
            Some((e, _)) if self.numbers.binary_search(&e).is_ok() && number_gap(&s[e..h.start]) => Prev::Number,
            Some((_, b)) if b != 0 && clean(&gap, cl) => Prev::Word(b),
            _ if number(s, h.start, cl) => Prev::Number,
            None => Prev::At(Bound::Edge),
            Some((e, _))
                if (!gap.contains(stop)
                    || s[h.start..].starts_with(char::is_lowercase) && gap.trim_end().ends_with(stop))
                    && breaks(&gap) < 2
                    && !s[e..h.start].match_indices('\n').any(|(k, _)| cut_at(s, e + k, cl)) =>
            {
                Prev::At(Bound::Break)
            }
            Some(_) => Prev::At(Bound::Stop),
        };
        // A phrase (Language::phrase) goes before the rules (Context::decide).
        if !sound
            && target & self.lang.context.phrase_bit != 0
            && next.is_some_and(|(key, _)| self.lang.phrase(h.key, key))
        {
            return Some(Action::Form(0));
        }
        // The bound after: Space before a next word, else Edge at the end of the text, Stop, Pause or Break. A closing
        // quote before a letter opens a quote (that "the) and is no stop. Long texts are cut at blank lines.
        let gap = gap_after(s, h.end);
        let rest = gap.trim_start();
        // A sign, also several (auf", or auf,"), before whitespace is a pause.
        let past = gap.trim_start_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace());
        let sign = past.len() < gap.len() && !past.starts_with(char::is_alphanumeric);
        let right = if next.is_some() {
            Bound::Space
        } else if rest.is_empty() {
            Bound::Edge
        } else if breaks(&gap[..gap.len() - rest.len()]) >= 2
            || rest.starts_with(|c| cl.is(c, STOP | CLOSE))
            || rest.strip_prefix(|c| cl.is(c, CLOSE_QUOTE)).is_some_and(|r| !r.starts_with(char::is_alphanumeric))
        {
            Bound::Stop
        } else if sign {
            Bound::Pause
        } else {
            Bound::Break
        };
        self.lang.context.decide(prev, target, right, next.map(|x| x.1), sound)
    }

    /// The word still held at the end of the text s, with its reading where the chain ends (see push).
    pub fn finish(&mut self, s: &str) -> Option<(Held<'a>, Option<Packed>)> {
        let h = self.held.take()?;
        let (reading, _) = self.take(s, &h, None);
        Some((h, reading))
    }
}

/// The reading of token t if it is an ending written apart from the word before it (Language::detached): prev, the end
/// byte of its key and its reading, stands before whitespace without a line break (Lockheed 's, Mr. 's). The driver
/// calls it before the walk, so the ending keeps its alternatives in read.
pub(crate) fn apart<'a>(
    lang: &'a Language,
    s: &str,
    t: &Token,
    key: &str,
    prev: Option<(usize, &Packed)>,
) -> Option<&'a Packed> {
    if t.key_start == t.start {
        return None;
    }
    let (end, prev) = prev?;
    let gap = s.get(end..t.key_start)?;
    if gap.is_empty() || !gap.chars().all(char::is_whitespace) || breaks(gap) > 0 {
        return None;
    }
    lang.detached(key, prev)
}
