//! Context rules: the reading a word takes before its next word (French liaison les amis, English the apple, Korean
//! 밥 먹어 pam mʌkʌ), or the onset it gives its next word (Korean 할 수 hal s͈u). The rules are data of the model file
//! (section context, parsed in load.rs). text.rs Walk applies them.
//!
//! Terms:
//! - Target word: the word a rule tests, whose own reading or next word's onset may change. The next and prev words
//!   stand right after and before it.
//! - Gap: what stands between the target and the next word (see Gap).
//! - Chain: the words a rule may bridge. Punctuation, a number, a blank line or a word without a reading ends it.
//! - Set: a named word list of the model file, or a phone class: a named phone list, which holds the next word by its
//!   first phone and the target and prev word by their last phone, stress marks skipped. Set bits: a u64 per word,
//!   one bit per set it is in, cached next to its reading (see VOWEL).
//! - Form: the reading the target word takes when a rule fires (Language::take).
//! - Phrase: a pair of target and next word whose target takes its form before the rules (Nations unies).

use crate::text::{CAPS, Packed};
use crate::word::{Language, STRESS};
use rustc_hash::{FxHashMap, FxHashSet};

/// The set bit of a vowel-initial word. Bit k + 1 says the word is in the named set k of the model file.
pub const VOWEL: u64 = 1;

/// The gap a rule bridges.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// Whitespace with at most one line break, and opening quotes after it (les « experts », text.rs clean).
    Space,
    /// Between a host and its enclitic inside one word (est-il).
    Hyphen,
}

/// What stands before the target word: a word across a clean gap with its target bits, the start of a sentence, a
/// number right before it, or anything else.
#[derive(Clone, Copy)]
pub enum Prev {
    Word(u64),
    Start,
    Number,
    Other,
}

/// What a matching rule does: keep the target's reading and stop, have the target take its form from form table k
/// (Language::take, only k = 0 falls back to the liaison form), rewrite the first phone of the next word by onset
/// map k (Korean 할 수 hal s͈u), the last phone of the target by coda map k (Korean 밥 먹어 pam mʌkʌ), or both by
/// pair map k (Korean 못 해 mo tʰɛ). See Context::rewrite.
#[derive(Clone, Copy)]
pub enum Action {
    Keep,
    Form(usize),
    Onset(usize),
    Coda(usize),
    Pair(usize),
}

/// One rule: it matches when the gap is gap and every test passes. The masks are masks of set bits.
pub struct Rule {
    /// The prev word is in one of these (0: no test unless start or number) and in none of prev_none.
    pub prev_any: u64,
    pub prev_none: u64,
    /// The target word is in one of these (0: no test).
    pub target_any: u64,
    /// The next word is in all of these and none of next_none. Both 0 also match where the chain ends.
    pub next_all: u64,
    pub next_none: u64,
    pub gap: Gap,
    /// START among the prev sets: also match where a sentence starts at the target word (Est bon).
    pub start: bool,
    /// NUMBER among the prev sets: also match where a number stands right before it (10:30 am).
    pub number: bool,
    /// BREAK as the next set: match only where the chain ends (De plus, il).
    pub end: bool,
    /// STOP as the next set: match only where the chain ends at . ! ? … ; : or a closing bracket or quote (a straight
    /// quote or ’ only where no letter follows), before a blank line or at the end of the text (Yes, I can.), not before a
    /// number or another symbol.
    pub stop: bool,
    pub then: Action,
}

/// The context table of one language. Empty for a language without one, and then no rule fires.
#[derive(Default)]
pub struct Context {
    /// Word to the bits of the sets that list it.
    pub words: FxHashMap<String, u64>,
    /// Ending to the bits of the sets that list it (a member -able): a longer word with this ending is in them.
    pub endings: Vec<(String, u64)>,
    /// Words whose onset counts as a vowel or as a consonant, whatever their first phone. A hyphen word counts by
    /// its first part too.
    pub vowel_initial: FxHashSet<String>,
    pub consonant_initial: FxHashSet<String>,
    /// Last letter to the liaison phone it gives when the reading leaves it silent.
    pub liaison: FxHashMap<char, String>,
    /// Form tables. Table 0 (form) holds the own forms, which replace the derived one. A rule with Form(k) takes the
    /// form of table k (six si before a consonant), and for k > 0 a word that table does not hold keeps its reading.
    pub tables: Vec<FxHashMap<String, Packed>>,
    /// Onset and coda maps: phone to the phones that replace it as the first phone of the next word (Action::Onset)
    /// or as the last phone of the target (Action::Coda).
    pub onsets: Vec<FxHashMap<String, Packed>>,
    pub codas: Vec<FxHashMap<String, Packed>>,
    /// Pair maps: the last phone of the target and the first phone of the next word, joined by a space, to the
    /// phones that replace each (Action::Pair). The next word gets at least one phone (load.rs), and a pair that
    /// would leave the target none does not apply.
    pub pairs: Vec<FxHashMap<String, (Packed, Packed)>>,
    /// Phone to the set bits of the phone classes that hold it.
    pub classes: FxHashMap<String, u64>,
    /// The rules in file order. The first that matches decides.
    pub rules: Vec<Rule>,
    pub phrases: FxHashSet<String>,
    /// The set bit of the first words of the phrases, 0 without phrases.
    pub phrase_bit: u64,
    /// The union of target_any over the space-gap rules and the phrase bit. A word without one of these bits never
    /// looks at its next word.
    pub gate: u64,
}

/// The reading a target word takes: its own, a whole form, or its own with one phone appended.
pub enum Take<'a> {
    Keep,
    Whole(Packed),
    Append(&'a str),
}

impl Take<'_> {
    /// The reading this take makes of the word's own reading r.
    pub fn apply(&self, r: &Packed) -> Packed {
        match self {
            Take::Keep => r.clone(),
            Take::Whole(p) => p.clone(),
            Take::Append(x) => Packed::new(&r.phones().into_iter().chain([*x]).map(String::from).collect::<Vec<_>>()),
        }
    }
}

impl Context {
    /// The action of the first rule that matches (see Rule). next is None where the chain ends after the target word.
    pub fn decide(&self, prev: Prev, target: u64, next: Option<u64>, stop: bool, gap: Gap) -> Option<Action> {
        self.rules
            .iter()
            .find(|r| {
                r.gap == gap
                    && match (prev, r.prev_any == 0 && !r.start && !r.number) {
                        (Prev::Word(p), open) => (open || p & r.prev_any != 0) && p & r.prev_none == 0,
                        (Prev::Start, open) => open || r.start,
                        (Prev::Number, open) => open || r.number,
                        (Prev::Other, open) => open,
                    }
                    && (r.target_any == 0 || target & r.target_any != 0)
                    && next.map_or(r.next_all == 0 && r.next_none == 0 && (stop || !r.stop), |n| {
                        !r.end && n & r.next_all == r.next_all && n & r.next_none == 0
                    })
            })
            .map(|r| r.then)
    }

    /// The first phone of reading r (last: its last phone), stress marks skipped.
    pub fn edge(r: &Packed, last: bool) -> Option<&str> {
        let mut solid = r.phones().into_iter().filter(|p| *p != STRESS);
        if last { solid.next_back() } else { solid.next() }
    }

    /// Reading r with its first phone (last: its last phone), stress marks skipped, replaced by the phones to, None
    /// if r would keep no phone. The stress marks stay.
    pub fn rewrite(r: &Packed, to: &Packed, last: bool) -> Option<Packed> {
        let mut phones = r.phones();
        let solid = |p: &&str| *p != STRESS;
        let i = if last { phones.iter().rposition(solid)? } else { phones.iter().position(solid)? };
        phones.splice(i..=i, to.phones());
        phones.iter().any(solid).then(|| Packed::new(&phones.into_iter().map(String::from).collect::<Vec<_>>()))
    }
}

impl Language {
    /// The lower-cased word of a cache key: without CAPS, a leading dot, the rest from its first dot and the
    /// apostrophes and hyphens at its edges, through Language::straight. Not transliterated, so où is not ou.
    fn lower_key(&self, key: &str) -> String {
        let key = key.strip_prefix(CAPS).unwrap_or(key);
        let core = key.strip_prefix('.').unwrap_or(key);
        let word = core.split_once('.').map_or(core, |x| x.0);
        let word = self.straight(word);
        let word = word.trim_matches(['-', '\'']);
        // A single ASCII capital stays: it is an initial (M Harris, groupe D), not a table word. An accented one is a
        // word in capitals (DEUX À TROIS).
        if word.chars().count() == 1 && word.chars().all(|c| c.is_ascii_uppercase()) {
            word.into()
        } else {
            word.to_lowercase()
        }
    }

    /// Whether the words with cache keys target and next are a phrase, or the last hyphen part of target and next are
    /// one and table 0 holds that part (vingt-neuf ans as neuf ans, but not tout-petit à as petit à).
    pub fn phrase(&self, target: &str, next: &str) -> bool {
        let (l, n) = (self.lower_key(target), self.lower_key(next));
        let listed = |l: &str| self.context.phrases.contains(&format!("{l} {n}"));
        listed(&l)
            || l.rsplit_once('-').is_some_and(|(_, part)| self.context.tables[0].contains_key(part) && listed(part))
    }

    /// The host of lower-cased word w without its proclitic (qu'un gives un), else w.
    fn host<'w>(&self, w: &'w str) -> &'w str {
        match w.find('\'') {
            Some(i) if self.clitics.contains_key(&w[..=i]) => &w[i + 1..],
            _ => w,
        }
    }

    /// The set bits of the word with cache key key and reading r, as (target, next): the bits it has as the target or
    /// prev word, with the phone classes of its last phone, and as the next word, with those of its first phone. A
    /// word without a reading has none.
    pub fn bits(&self, key: &str, r: &Packed) -> (u64, u64) {
        let c = &self.context;
        if r.is_empty() {
            return (0, 0);
        }
        let w = self.lower_key(key);
        let host = self.host(&w);
        let mut b = c.words.get(&w).copied().unwrap_or(0);
        b |= c.endings.iter().filter(|(e, _)| w.len() > e.len() && w.ends_with(e.as_str())).fold(0, |m, (_, x)| m | x);
        let first = w.split('-').next().unwrap_or(&w);
        let listed = |s: &FxHashSet<String>| s.contains(&w) || s.contains(first);
        // VOWEL: the word or its first hyphen part is in vowel_initial, or the first phone of r is a vowel and neither
        // is in consonant_initial.
        let mut solid = r.phones().into_iter().filter(|p| *p != STRESS);
        let head = solid.next();
        let tail = solid.next_back().or(head);
        let class = |p: Option<&str>| p.and_then(|p| c.classes.get(p)).copied().unwrap_or(0);
        let onset = head.is_some_and(|p| self.crf.spelling.vowel(p));
        if listed(&c.vowel_initial) || onset && !listed(&c.consonant_initial) {
            b |= VOWEL;
        }
        // The target role adds the sets of the host after a proclitic (qu'ils links like ils, but qu'en is not en after
        // plus) and the phrase bit of the last hyphen part if table 0 holds it (see phrase).
        let part = w
            .rsplit_once('-')
            .filter(|(_, p)| c.tables.first().is_some_and(|t| t.contains_key(*p)))
            .map_or(0, |(_, p)| c.words.get(p).copied().unwrap_or(0) & c.phrase_bit);
        (b | c.words.get(host).copied().unwrap_or(0) | part | class(tail), b | class(head))
    }

    /// The form of the word with cache key key and reading r in form table k (Action::Form), else its own reading.
    pub fn take(&self, key: &str, r: &Packed, k: usize) -> Take<'_> {
        let c = &self.context;
        let table = &c.tables[k];
        let w = self.lower_key(key);
        if let Some(f) = table.get(&w) {
            return Take::Whole(f.clone());
        }
        // The host after a proclitic: l'ancien is l and the form of ancien.
        let host = self.host(&w);
        if let Some(f) = table.get(host) {
            let clitic = &self.clitics[&w[..w.len() - host.len()]];
            return Take::Whole(Packed::new(
                &clitic.phones().into_iter().chain(f.phones()).map(String::from).collect::<Vec<_>>(),
            ));
        }
        // The last part of a hyphen word whose reading ends in the reading of that part alone: vingt-six is vɛ̃t and
        // the form siz.
        if let Some((_, part)) = w.rsplit_once('-')
            && let Some(f) = table.get(part)
        {
            let (own, alone) = (r.phones(), self.word(part));
            let alone = alone.phones();
            if own.len() > alone.len() && own.ends_with(&alone) {
                return Take::Whole(Packed::new(
                    &own[..own.len() - alone.len()]
                        .iter()
                        .chain(&f.phones())
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>(),
                ));
            }
        }
        if k > 0 {
            return Take::Keep;
        }
        // Table 0 only: the liaison phone of the last letter is appended when r does not end in the last phone of that
        // letter's first label with phones, so the letter is silent (les l e, pensent p ɑ̃ s, but ours u ʁ s has none).
        let Some(last) = w.chars().next_back() else { return Take::Keep };
        let (Some(phone), Some(&i)) = (c.liaison.get(&last), self.crf.index.get(&last)) else { return Take::Keep };
        let end = r.phones().into_iter().rfind(|p| *p != STRESS);
        let main = self.crf.letters[i].labels.iter().find_map(|y| y.last()).map(|p| &**p);
        if end == main { Take::Keep } else { Take::Append(phone) }
    }
}
