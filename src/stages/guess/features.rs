//! Orthographic syllables and the feature keys of the CRF. The key functions build each key through the trait Key.

use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick, is_nfd_quick};

/// The widest context in letters on one side of a position, and the width of the # padding.
const WINDOW: usize = 4;

/// The spelling facts of a language, the spelling section of the model file.
#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Spelling {
    pub vowel_letters: FxHashSet<char>,
    /// Pairs of vowel letters that start a new syllable, so a vowel group is cut between them.
    pub hiatus: FxHashSet<(char, char)>,
    /// The onsets: the letter strings that may start a syllable, "" included.
    pub onset_letters: FxHashSet<String>,
    /// Letters that close the syllable of the vowel group they follow (x).
    pub closing_letters: Vec<String>,
    /// Letters that make the syllable of the vowel group they follow long (German h, ß).
    pub lengthening_letters: Vec<String>,
    /// In the last syllable, a single final consonant letter leaves it open (letter keys).
    pub final_consonant_open: bool,
    /// The same for the CLOSED stress key.
    pub stress_final_consonant_open: bool,
    /// Letter to class symbol, an upper-case letter other than V, C and the other class symbols (F front, N nasal).
    pub classes: FxHashMap<char, char>,
    /// Whether words have a stressed syllable (lexical), only the phrase does (phrase), or neither (none).
    pub stress: Stress,
    /// The vowel phones. A label holds a vowel when one of its phones is one of them.
    pub vowel_phones: FxHashSet<String>,
    /// The Unicode normalization form of the letters, keys and words of the model (NFD for Korean jamo).
    pub form: Form,
    /// Whether the language writes apostrophes (l'air, don't). Where not (Korean), they and accents never join two
    /// runs.
    pub apostrophe: bool,
    /// Letters that make a guessed word without a vowel read empty instead of spelled (en, de: h, as in hmm, Hz).
    pub symbol_letters: FxHashSet<char>,
    /// The longest word of one letter repeated that is spelled (3: www). A longer one reads as its letter once (kkkkk).
    pub spelled_repeats: usize,
}

impl Spelling {
    pub fn vowel(&self, phone: &str) -> bool {
        self.vowel_phones.contains(phone)
    }

    /// Whether the letters cs hold a vowel letter, each compared in lower case. A caller that wants the letters of
    /// the alphabet passes them transliterated (Language::transliterate).
    pub fn vowel_letter_in(&self, cs: impl IntoIterator<Item = char>) -> bool {
        cs.into_iter().flat_map(char::to_lowercase).any(|c| self.vowel_letters.contains(&c))
    }
}

/// Where a language has stress.
#[derive(serde::Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Stress {
    /// A reading has ˈ before its stressed syllable.
    Lexical,
    /// Stress falls on the phrase (French): a reading has no ˈ, but q is still predicted and conditions the labels.
    Phrase,
    /// No stress: every word has the one candidate None, so no stress keys and no q keys.
    #[default]
    None,
}

/// The Unicode normalization form that the reader puts every word into (scan.rs straight).
#[derive(serde::Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    #[default]
    Nfc,
    /// Decomposed: a Hangul syllable becomes its two or three conjoining jamo.
    Nfd,
}

impl Form {
    /// s in this form, borrowed if the quick check finds it already is.
    pub fn apply(self, s: &str) -> Cow<'_, str> {
        let quick = match self {
            Form::Nfc => is_nfc_quick(s.chars()),
            Form::Nfd => is_nfd_quick(s.chars()),
        };
        match (quick, self) {
            (IsNormalized::Yes, _) => Cow::Borrowed(s),
            (_, Form::Nfc) => Cow::Owned(s.nfc().collect()),
            (_, Form::Nfd) => Cow::Owned(s.nfd().collect()),
        }
    }
}

/// The orthographic syllables of a word: each vowel group is one, also a silent one (French final e).
pub struct Syllables {
    /// The vowel groups as letter ranges start..end. A vowel group is a run of vowel letters, cut between two
    /// letters listed as hiatus.
    pub groups: Vec<(usize, usize)>,
    /// The syllable number of each letter. Consonants before the first group belong to syllable 0.
    syllable_of: Vec<usize>,
    /// The type of each syllable: O open, C closed, L long.
    syllable_type: Vec<char>,
    /// The word with WINDOW # (the word edge) on each side.
    padded: Vec<char>,
    /// padded as kinds: V vowel letter, C other letter, # edge.
    kinds: Vec<char>,
    /// kinds with the class symbol in place of V or C for a letter that has a class.
    classes: Vec<char>,
}

/// The enum Head and HEADS, the names of the heads in the same order, so Head as usize indexes HEADS.
macro_rules! heads {
    ($(#[$doc:meta])* $($head:ident $name:literal),* $(,)?) => {
        $(#[$doc])*
        #[derive(Clone, Copy)]
        pub enum Head { $($head),* }
        /// The head names, in the order of Head.
        pub const HEADS: [&str; [$($name),*].len()] = [$($name),*];
    };
}

heads! {
/// The key heads, grouped below by kind. The key code of a head is its position + 1.
///
/// Letter keys of position i (letter_keys, # is the word edge):
/// - BIAS: always on.
/// - WINDOW l_r: the letters around i, 1 to 4 in all (WINDOW _s# is s and the word end to the right).
/// - KIND l_r: the kinds around i (V vowel, C consonant), (left, right) widths (1, 0), (0, 1), (1, 1), (2, 0), (0, 2).
/// - CLASS l_r: KIND with the class symbols in place of V and C.
/// - LETTER_KIND l_r: the letter to the left and the kind to the right. KIND_LETTER l_r: the reverse.
/// - SYLLABLE_TYPE t last: the type (O, C, L) of a vowel letter's syllable, and 1 if it is the last.
///
/// Q keys of position i, which also read q (q_keys, none if the word has no vowel letter):
/// - DISTANCE p: syllables from the letter to the stressed one, -3 to 3, Q on the stressed letter. With phrase
///   stress p is B before, 0 in and A after the stressed syllable.
/// - DISTANCE_CONTEXT x_ p, _x p, x_y p: DISTANCE with the letter to the left, to the right or both.
/// - STRESSED_SYLLABLE_TYPE t last stressed (vowel letters only): SYLLABLE_TYPE plus 1 if the syllable is stressed.
/// - STRESSED_VOWEL v n: a vowel letter v of the stressed syllable and the syllables after it, up to 3.
///
/// Stress keys of candidate q, read from the vowel group gi of q (stress_keys):
/// - FINAL, ANTEPENULT, PREANTEPENULT: the place of the group from the end, PREANTEPENULT the fourth or earlier.
///   The penult has none.
/// - INITIAL: the first group.
/// - DIACRITIC: q has a diacritic (its NFD has more than one character).
/// - CLOSED: the syllable type of the group is C, with stress_final_consonant_open.
/// - SUFFIX n end: the word ends in end, 1 to 6 letters, and the group is n from the end, capped at 5.
/// - PREFIX n start: the word starts with start, 1 to 4 letters, never the whole word, the group n from the start,
///   capped at 5.
/// - GROUP l_r group: the group letters with 0 to 4 padded letters on each side, at least one in all.
/// - GROUP_LETTER l_r k group: in a group of two or more letters, q is its letter k (0 the first), with 0 to 4
///   padded letters on each side. With DIACRITIC the only stress keys that depend on which letter of the group is q.
    Diacritic "DIACRITIC", Antepenult "ANTEPENULT", SyllableType "SYLLABLE_TYPE", Closed "CLOSED",
    StressedSyllableType "STRESSED_SYLLABLE_TYPE", Final "FINAL", Distance "DISTANCE",
    DistanceContext "DISTANCE_CONTEXT", Initial "INITIAL", Kind "KIND", Class "CLASS", LetterKind "LETTER_KIND",
    Prefix "PREFIX", Preantepenult "PREANTEPENULT", Suffix "SUFFIX", Group "GROUP", StressedVowel "STRESSED_VOWEL",
    Window "WINDOW", KindLetter "KIND_LETTER", Bias "BIAS", GroupLetter "GROUP_LETTER",
}
/// Bits per symbol of a key code. Codes 1 to 21 are the heads, 22 to 127 the symbols, 0 is no symbol.
const CODE_BITS: u32 = 7;
/// The most symbols of a key code, the head included: 18 * 7 = 126 bits fit in a u128. A model with a longer key is
/// refused at load.
const CODE_LEN: u32 = u128::BITS / CODE_BITS;

/// The symbol table of the key codes: character to its 7-bit code, 0 if none, and the number of symbols so far. load.rs
/// fills it from the key names of the model.
#[derive(Default)]
pub struct KeySymbols(Vec<u8>, u8);

impl KeySymbols {
    /// The code of c, 0 if it has none.
    pub fn code(&self, c: char) -> u8 {
        self.0.get(c as usize).copied().unwrap_or(0)
    }

    /// The code of c, a new one if it has none yet.
    fn add(&mut self, c: char) -> u8 {
        let i = c as usize;
        // At most 106 symbols, below U+10000. A key with a character beyond that fails name_code.
        if self.code(c) == 0 && i < 1 << 16 && (self.1 as usize) < (1 << CODE_BITS) - 1 - HEADS.len() {
            self.0.resize(self.0.len().max(i + 1), 0);
            self.1 += 1;
            self.0[i] = HEADS.len() as u8 + self.1;
        }
        self.code(c)
    }
}

fn text(w: &[char]) -> String {
    w.iter().collect()
}

/// The vowel groups of w.
fn groups(w: &[char], spelling: &Spelling) -> Vec<(usize, usize)> {
    let (mut g, mut k) = (vec![], 0);
    while k < w.len() {
        if spelling.vowel_letters.contains(&w[k]) {
            let mut e = k + 1;
            while e < w.len() && spelling.vowel_letters.contains(&w[e]) && !spelling.hiatus.contains(&(w[e - 1], w[e]))
            {
                e += 1;
            }
            g.push((k, e));
            k = e;
        } else {
            k += 1;
        }
    }
    g
}

/// The stress candidates with their group: every letter of every vowel group, or (None, 0) for a word without stress.
pub fn candidates(groups: &[(usize, usize)], stress: Stress) -> Vec<(Option<usize>, usize)> {
    let cs: Vec<(Option<usize>, usize)> =
        groups.iter().enumerate().flat_map(|(gi, &(a, e))| (a..e).map(move |q| (Some(q), gi))).collect();
    if cs.is_empty() || stress == Stress::None { vec![(None, 0)] } else { cs }
}

/// The type of the syllable of group gi, from the consonant letters between it and the next group: L (long), C
/// (closed) or O (open).
fn syllable_type(w: &[char], gs: &[(usize, usize)], gi: usize, spelling: &Spelling, extra: bool) -> char {
    let nxt = if gi + 1 < gs.len() { gs[gi + 1].0 } else { w.len() };
    let cons = text(&w[gs[gi].1..nxt]);
    if spelling.lengthening_letters.iter().any(|x| cons.starts_with(x.as_str())) {
        return 'L';
    }
    if spelling.closing_letters.iter().any(|x| cons.starts_with(x.as_str())) {
        return 'C';
    }
    // Before another group the syllable is open if all the letters are an onset, so all go to the next syllable.
    if gi + 1 < gs.len() {
        return if spelling.onset_letters.contains(&cons) { 'O' } else { 'C' };
    }
    // The last syllable is open without a consonant letter, or with one when extra is set.
    if cons.chars().count() > usize::from(extra) { 'C' } else { 'O' }
}

/// Split w into orthographic syllables. The longest onset of the consonant letters between two groups goes to the next
/// syllable.
pub fn syllables(w: &[char], spelling: &Spelling) -> Syllables {
    let gs = groups(w, spelling);
    let mut syllable_of = vec![0; w.len()];
    for (gi, &(a, e)) in gs.iter().enumerate() {
        let nxt = if gi + 1 < gs.len() { gs[gi + 1].0 } else { w.len() };
        let o = if gi + 1 < gs.len() {
            (0..=nxt - e).find(|&n| spelling.onset_letters.contains(&text(&w[e + n..nxt]))).unwrap_or(nxt - e)
        } else {
            nxt - e
        };
        syllable_of[a..e + o].fill(gi);
        syllable_of[e + o..nxt].fill(gi + 1);
    }
    let syllable_type =
        (0..gs.len()).map(|gi| syllable_type(w, &gs, gi, spelling, spelling.final_consonant_open)).collect();
    let mut padded = vec!['#'; WINDOW];
    padded.extend_from_slice(w);
    padded.extend(std::iter::repeat_n('#', WINDOW));
    let kinds: Vec<char> = padded
        .iter()
        .map(|&c| {
            if c == '#' {
                '#'
            } else if spelling.vowel_letters.contains(&c) {
                'V'
            } else {
                'C'
            }
        })
        .collect();
    let classes = padded.iter().zip(&kinds).map(|(c, &x)| *spelling.classes.get(c).unwrap_or(&x)).collect();
    Syllables { groups: gs, syllable_of, syllable_type, padded, kinds, classes }
}
/// The symbols that the keys of one word are built from, each as S (the reader takes 7-bit codes), looked up once per
/// word.
pub struct KeyTable<S> {
    s: Vec<S>,
    k: Vec<S>,
    kn: Vec<S>,
    types: Vec<S>,
    space: S,
    under: S,
    minus: S,
    q: S,
    after: S,
    before: S,
    digits: [S; 10],
}

impl<S: Copy> KeyTable<S> {
    /// The table of a word, with one giving the symbol of a character.
    pub fn new(syl: &Syllables, one: impl Fn(char) -> S) -> KeyTable<S> {
        let all = |x: &[char]| x.iter().map(|&c| one(c)).collect::<Vec<S>>();
        KeyTable {
            s: all(&syl.padded),
            k: all(&syl.kinds),
            kn: all(&syl.classes),
            types: all(&syl.syllable_type),
            space: one(' '),
            under: one('_'),
            minus: one('-'),
            q: one('Q'),
            after: one('A'),
            before: one('B'),
            digits: std::array::from_fn(|d| one(char::from_digit(d as u32, 10).unwrap())),
        }
    }
}

/// A key being built, symbol by symbol after its head. Training builds its key names with the same functions.
pub trait Key: Clone {
    /// The symbol type of the KeyTable the key is built from.
    type S: Copy;
    /// The key of a head alone.
    fn head(head: Head) -> Self;
    /// Add a letter, kind, class or type symbol.
    fn put(self, x: Self::S) -> Self;
    /// Add a separator: the space before a part or the _ of l_r.
    fn sep(self, x: Self::S) -> Self;
    /// Add the small integer x.
    fn int(self, t: &KeyTable<Self::S>, x: i64) -> Self;
}

/// The key so far and the space before its next part.
fn part<K: Key>(k: K, t: &KeyTable<K::S>) -> K {
    k.sep(t.space)
}

fn all<K: Key>(k: K, x: &[K::S]) -> K {
    x.iter().fold(k, |k, &x| k.put(x))
}

/// l_r: the symbols left and right of a position. Either side may be empty.
fn around<K: Key>(k: K, t: &KeyTable<K::S>, l: &[K::S], r: &[K::S]) -> K {
    all(all(k, l).sep(t.under), r)
}

/// A key code being built: the code so far, its length in symbols and whether every symbol had a code. No symbol has
/// code 0, so different keys give different codes.
#[derive(Clone, Copy)]
pub struct KeyCode(u128, u32, bool);

impl KeyCode {
    /// The code. None if a symbol had no code or the key is too long.
    pub fn code(self) -> Option<u128> {
        (self.2 && self.1 <= CODE_LEN).then_some(self.0)
    }
}

impl Key for KeyCode {
    type S = u8;

    fn head(head: Head) -> KeyCode {
        KeyCode(head as u128 + 1, 1, true)
    }

    fn put(self, x: u8) -> KeyCode {
        KeyCode(self.0 << CODE_BITS | x as u128, self.1 + 1, self.2 & (x > 0))
    }

    fn sep(self, x: u8) -> KeyCode {
        self.put(x)
    }

    /// Only -9 to 9 have a code.
    fn int(self, t: &KeyTable<u8>, x: i64) -> KeyCode {
        let k = if x < 0 { self.put(t.minus) } else { self };
        k.put(t.digits.get(x.unsigned_abs() as usize).copied().unwrap_or(0))
    }
}

/// The code of a key name from the model file, its characters added to sym. None for an unknown head, a character that
/// can have no code or a key too long.
pub fn name_code(sym: &mut KeySymbols, name: &str) -> Option<u128> {
    let cut = name.find(' ').unwrap_or(name.len());
    let head = KeyCode(HEADS.iter().position(|h| *h == &name[..cut])? as u128 + 1, 1, true);
    name[cut..].chars().fold(head, |k, c| k.put(sym.add(c))).code()
}

/// The keys one letter narrower than that of code c, without the first letter of its context and without the last one:
/// the context is l_r (its _ stays), or the end or start of a SUFFIX or PREFIX. A key without a context has none.
pub fn narrower(sym: &KeySymbols, c: u128) -> [Option<u128>; 2] {
    let n = (u128::BITS - c.leading_zeros()).div_ceil(CODE_BITS);
    let at = |i: u32| (c >> (CODE_BITS * (n - 1 - i))) as u8 & 0x7f;
    let without = |i: u32| {
        let low = CODE_BITS * (n - 1 - i);
        c >> (low + CODE_BITS) << low | c & ((1 << low) - 1)
    };
    let find = |from: u32, x: char| (from..n).find(|&i| at(i) == sym.code(x));
    match HEADS[at(0) as usize - 1] {
        "SUFFIX" => [(n > 5).then(|| without(4)), None],
        "PREFIX" => [(n > 5).then(|| without(n - 1)), None],
        _ => {
            let Some(under) = find(1, '_') else { return [None; 2] };
            let end = find(under, ' ').unwrap_or(n);
            [(under > 2).then(|| without(2)), (end > under + 1).then(|| without(end - 1))]
        }
    }
}

/// Call f with each context of up to WINDOW letters to the left and to the right, up to both in all. f says whether the
/// model has the key of that context or a wider one. Where it has none, the wider contexts are left out.
fn contexts(both: usize, mut f: impl FnMut(usize, usize) -> bool) {
    let mut right = WINDOW;
    for a in 0..=WINDOW.min(both) {
        match (0..=right.min(both - a)).find(|&b| !f(a, b)) {
            Some(0) => return,
            Some(b) => right = b - 1,
            None => {}
        }
    }
}

/// Emit the stress keys of candidate q in group gi (see Head). None emits nothing. f says whether the model has the key
/// or one that is the same with a wider context (narrower).
pub fn stress_keys<K: Key>(
    w: &[char],
    syl: &Syllables,
    t: &KeyTable<K::S>,
    q: Option<usize>,
    gi: usize,
    spelling: &Spelling,
    f: &mut impl FnMut(K) -> bool,
) {
    let Some(q) = q else { return };
    let gs = &syl.groups;
    let (a, e) = gs[gi];
    let (from_end, from_start) = (gs.len() - gi, gi + 1);
    match from_end {
        1 => f(K::head(Head::Final)),
        2 => false,
        3 => f(K::head(Head::Antepenult)),
        _ => f(K::head(Head::Preantepenult)),
    };
    if from_start == 1 {
        f(K::head(Head::Initial));
    }
    if std::iter::once(w[q]).nfd().nth(1).is_some() {
        f(K::head(Head::Diacritic));
    }
    if syllable_type(w, gs, gi, spelling, spelling.stress_final_consonant_open) == 'C' {
        f(K::head(Head::Closed));
    }
    let n = w.len();
    let s = &t.s;
    let word = &s[WINDOW..WINDOW + n];
    let suffix = part(part(K::head(Head::Suffix), t).int(t, from_end.min(5) as i64), t);
    (1..=n.min(6)).all(|k| f(all(suffix.clone(), &word[n - k..])));
    let prefix = part(part(K::head(Head::Prefix), t).int(t, from_start.min(5) as i64), t);
    (1..=n.saturating_sub(1).min(4)).all(|k| f(all(prefix.clone(), &word[..k])));
    let (a2, b2) = (a + WINDOW, e + WINDOW);
    let near = |h, i, j| part(around(part(K::head(h), t), t, &s[a2 - i..a2], &s[b2..b2 + j]), t);
    contexts(2 * WINDOW, |i, j| i + j == 0 || f(all(near(Head::Group, i, j), &word[a..e])));
    if e - a > 1 {
        let letter = (q - a) as i64;
        contexts(2 * WINDOW, |i, j| f(all(part(near(Head::GroupLetter, i, j).int(t, letter), t), &word[a..e])));
    }
}

/// Emit the letter keys of position i, those that do not read q (see Head).
pub fn letter_keys<K: Key>(
    w: &[char],
    i: usize,
    spelling: &Spelling,
    syl: &Syllables,
    t: &KeyTable<K::S>,
    f: &mut impl FnMut(K) -> bool,
) {
    let (s, k, kn) = (&t.s, &t.k, &t.kn);
    let j = i + WINDOW;
    f(K::head(Head::Bias));
    let near = |h, x: &[K::S], a, b| around(part(K::head(h), t), t, &x[j - a..j], &x[j + 1..j + 1 + b]);
    contexts(WINDOW, |a, b| a + b == 0 || f(near(Head::Window, s, a, b)));
    for (h, x) in [(Head::Kind, k), (Head::Class, kn)] {
        let (left, right) = (f(near(h, x, 1, 0)), f(near(h, x, 0, 1)));
        for (a, b, narrower) in [(1, 1, left && right), (2, 0, left), (0, 2, right)] {
            if narrower {
                f(near(h, x, a, b));
            }
        }
    }
    f(around(part(K::head(Head::LetterKind), t), t, &s[j - 1..j], &k[j + 1..j + 2]));
    f(around(part(K::head(Head::KindLetter), t), t, &k[j - 1..j], &s[j + 1..j + 2]));
    if spelling.vowel_letters.contains(&w[i]) {
        let n = syl.syllable_of[i];
        let last = (n == syl.groups.len() - 1) as i64;
        f(part(part(K::head(Head::SyllableType), t).put(t.types[n]), t).int(t, last));
    }
}

/// Emit the keys of position i that read q (see Head). None emits nothing.
pub fn q_keys<K: Key>(
    w: &[char],
    i: usize,
    q: Option<usize>,
    spelling: &Spelling,
    syl: &Syllables,
    t: &KeyTable<K::S>,
    f: &mut impl FnMut(K) -> bool,
) {
    let Some(q) = q else { return };
    let j = i + WINDOW;
    let (n, last) = (syl.syllable_of[i], syl.groups.len() - 1);
    let d = n as i64 - syl.syllable_of[q] as i64;
    let pos = |k: K| {
        if i == q {
            k.put(t.q)
        } else if spelling.stress == Stress::Lexical {
            k.int(t, d.clamp(-3, 3))
        } else if d > 0 {
            k.put(t.after)
        } else if d < 0 {
            k.put(t.before)
        } else {
            k.int(t, 0)
        }
    };
    let (l, r) = (&t.s[j - 1..j], &t.s[j + 1..j + 2]);
    f(pos(part(K::head(Head::Distance), t)));
    let context = part(K::head(Head::DistanceContext), t);
    let left = f(pos(part(around(context.clone(), t, l, &[]), t)));
    if f(pos(part(around(context.clone(), t, &[], r), t))) && left {
        f(pos(part(around(context, t, l, r), t)));
    }
    if spelling.vowel_letters.contains(&w[i]) {
        let k = part(part(K::head(Head::StressedSyllableType), t).put(t.types[n]), t).int(t, (n == last) as i64);
        f(part(k, t).int(t, (d == 0) as i64));
        if d == 0 {
            f(part(part(K::head(Head::StressedVowel), t).put(t.s[j]), t).int(t, (last - n).min(3) as i64));
        }
    }
}
