//! Orthographic syllables and the feature keys of the CRF (terms in crf.rs). The key functions build each key through
//! the trait Key: the reader builds key codes (KeyCode), training the key names of the model file.

use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick, is_nfd_quick};

/// The widest context in letters on one side of a position, and the width of the # padding.
const WINDOW: usize = 4;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
/// The spelling facts of a language, the spelling section of the model file.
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
    /// Letter to class symbol, the upper-case first letter of the class name (front F, back B, nasal N). It
    /// differs from V, C and the other class symbols.
    pub classes: FxHashMap<char, char>,
    /// Whether words have a stressed syllable (lexical), only the phrase does (phrase), or neither (none).
    pub stress: Stress,
    /// The vowel phones. A label holds a vowel when one of its phones is one of them.
    pub vowel_phones: FxHashSet<String>,
    /// The Unicode normalization form of the letters, keys and words of the model (NFD for Korean jamo).
    pub form: Form,
    /// Whether the language writes apostrophes (l'air, don't). Where it does not (Korean writes ‘ ’ as quotes), the
    /// apostrophes and the accents typed for one neither join two runs nor stick to the edge of a key (text.rs scan).
    pub apostrophe: bool,
}

impl Spelling {
    pub fn vowel(&self, phone: &str) -> bool {
        self.vowel_phones.contains(phone)
    }
}

/// Where a language has stress.
#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Stress {
    /// A reading has ˈ before its stressed syllable.
    Lexical,
    /// Stress falls on the phrase (French): a reading has no ˈ, but q is still predicted and conditions the labels,
    /// and the DISTANCE keys say only before, in or after the stressed syllable.
    Phrase,
    /// No stress: every word has the one candidate None, so no stress keys and no q keys.
    None,
}

/// The Unicode normalization form that the reader puts every word into before anything else (word.rs straight).
/// Training puts its words into the same form with this code (tinyg2p_train.normalize).
#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Form {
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

/// The orthographic syllables of a word: each vowel group is one. A silent letter still makes a group (English and
/// French final e).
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

/// The key heads, grouped below by kind. Head as usize indexes HEADS, so both list the heads in the same order. The
/// key code of a head is its position + 1.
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
#[derive(Clone, Copy)]
pub enum Head {
    Diacritic,
    Antepenult,
    SyllableType,
    Closed,
    StressedSyllableType,
    Final,
    Distance,
    DistanceContext,
    Initial,
    Kind,
    Class,
    LetterKind,
    Prefix,
    Preantepenult,
    Suffix,
    Group,
    StressedVowel,
    Window,
    KindLetter,
    Bias,
    GroupLetter,
}

/// The head names, in the order of Head.
pub const HEADS: [&str; 21] = [
    "DIACRITIC",
    "ANTEPENULT",
    "SYLLABLE_TYPE",
    "CLOSED",
    "STRESSED_SYLLABLE_TYPE",
    "FINAL",
    "DISTANCE",
    "DISTANCE_CONTEXT",
    "INITIAL",
    "KIND",
    "CLASS",
    "LETTER_KIND",
    "PREFIX",
    "PREANTEPENULT",
    "SUFFIX",
    "GROUP",
    "STRESSED_VOWEL",
    "WINDOW",
    "KIND_LETTER",
    "BIAS",
    "GROUP_LETTER",
];
/// Bits per symbol of a key code. Codes 1 to 21 are the heads, 22 to 127 the symbols, 0 is no symbol.
const CODE_BITS: u32 = 7;
/// The most symbols of a key code, the head included: 18 * 7 = 126 bits fit in a u128. So a key has at most 17
/// symbols after its head, the spaces between parts included. A longer key never fires, and a model containing
/// one is refused at load.
const CODE_LEN: u32 = u128::BITS / CODE_BITS;

/// The symbol table of the key codes: character to its 7-bit code (0 if none), and the number of symbols so far.
/// load.rs fills it from every character after the head of the model's key names. A key with a character it lacks
/// has no code.
#[derive(Default)]
pub struct Symbols(Vec<u8>, u8);

impl Symbols {
    /// The code of c, 0 if it has none.
    pub fn code(&self, c: char) -> u8 {
        self.0.get(c as usize).copied().unwrap_or(0)
    }

    pub fn add(&mut self, name: &str) {
        for c in name.chars().skip_while(|&c| c != ' ') {
            let i = c as usize;
            // At most 106 symbols (codes 22 to 127), below U+10000. A model key with a character beyond that fails
            // name_code and the model is refused.
            if i < 1 << 16 && (self.1 as usize) < (1 << CODE_BITS) - 1 - HEADS.len() {
                if self.0.len() <= i {
                    self.0.resize(i + 1, 0);
                }
                if self.0[i] == 0 {
                    self.1 += 1;
                    self.0[i] = HEADS.len() as u8 + self.1;
                }
            }
        }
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

/// The stress candidates with their group: every letter of every vowel group. A word without a vowel letter, and
/// every word without stress, has the one candidate (None, 0), no stress.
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

/// Split w into orthographic syllables.
///
/// The consonant letters between two groups go to the next syllable as its longest onset, the rest stay with the
/// syllable before (a letter-level maximal onset).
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
/// The symbols that the keys of one word are built from, each as S: the padded word, its kinds and classes (as in
/// Syllables), the syllable types and the fixed symbols. The reader holds the 7-bit codes (Symbols::table), looked up
/// once per word. Training holds the characters themselves.
pub struct Table<S> {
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

impl<S: Copy> Table<S> {
    /// The table of a word, with one giving the symbol of a character.
    pub fn new(syl: &Syllables, one: impl Fn(char) -> S) -> Table<S> {
        let all = |x: &[char]| x.iter().map(|&c| one(c)).collect::<Vec<S>>();
        Table {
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

/// A key being built, symbol by symbol after its head. The key functions build every key through this trait, so the
/// reader (KeyCode) and training (the key names of the model file) get the same keys from the same code.
pub trait Key: Clone {
    /// The symbol type of the Table the key is built from.
    type S: Copy;
    /// The key of a head alone.
    fn head(head: Head) -> Self;
    /// Add a letter, kind, class or type symbol.
    fn put(self, x: Self::S) -> Self;
    /// Add a separator: the space before a part or the _ of l_r.
    fn sep(self, x: Self::S) -> Self;
    /// Add the small integer x.
    fn int(self, t: &Table<Self::S>, x: i64) -> Self;
}

/// The key so far and the space before its next part.
fn part<K: Key>(k: K, t: &Table<K::S>) -> K {
    k.sep(t.space)
}

fn all<K: Key>(k: K, x: &[K::S]) -> K {
    x.iter().fold(k, |k, &x| k.put(x))
}

/// l_r: the symbols left and right of a position. Either side may be empty.
fn around<K: Key>(k: K, t: &Table<K::S>, l: &[K::S], r: &[K::S]) -> K {
    all(all(k, l).sep(t.under), r)
}

/// A key code being built: the code so far, its length in symbols and whether every symbol had a code. Each symbol
/// shifts the code left by 7 bits. Codes are never 0 in any digit, so different keys give different codes.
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
    fn int(self, t: &Table<u8>, x: i64) -> KeyCode {
        let k = if x < 0 { self.put(t.minus) } else { self };
        k.put(t.digits.get(x.unsigned_abs() as usize).copied().unwrap_or(0))
    }
}

/// The code of a key name from the model file. None for an unknown head, an unknown character or a key too long.
pub fn name_code(sym: &Symbols, name: &str) -> Option<u128> {
    let cut = name.find(' ').unwrap_or(name.len());
    let head = KeyCode(HEADS.iter().position(|h| *h == &name[..cut])? as u128 + 1, 1, true);
    name[cut..].chars().fold(head, |k, c| k.put(sym.code(c))).code()
}

/// Emit the stress keys of candidate q in group gi (see Head). None emits nothing.
pub fn stress_keys<K: Key>(
    w: &[char],
    syl: &Syllables,
    t: &Table<K::S>,
    q: Option<usize>,
    gi: usize,
    spelling: &Spelling,
    f: &mut impl FnMut(K),
) {
    let Some(q) = q else { return };
    let gs = &syl.groups;
    let (a, e) = gs[gi];
    let (from_end, from_start) = (gs.len() - gi, gi + 1);
    match from_end {
        1 => f(K::head(Head::Final)),
        2 => {}
        3 => f(K::head(Head::Antepenult)),
        _ => f(K::head(Head::Preantepenult)),
    }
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
    for k in 1..=n.min(6) {
        f(all(suffix.clone(), &word[n - k..]));
    }
    let prefix = part(part(K::head(Head::Prefix), t).int(t, from_start.min(5) as i64), t);
    for k in 1..=n.saturating_sub(1).min(4) {
        f(all(prefix.clone(), &word[..k]));
    }
    let (a2, b2) = (a + WINDOW, e + WINDOW);
    for i in 0..=WINDOW {
        for j in 0..=WINDOW {
            let (l, r) = (&s[a2 - i..a2], &s[b2..b2 + j]);
            if i + j > 0 {
                f(all(part(around(part(K::head(Head::Group), t), t, l, r), t), &word[a..e]));
            }
            if e - a > 1 {
                let k = part(around(part(K::head(Head::GroupLetter), t), t, l, r), t).int(t, (q - a) as i64);
                f(all(part(k, t), &word[a..e]));
            }
        }
    }
}

/// Emit the letter keys of position i, those that do not read q (see Head).
pub fn letter_keys<K: Key>(
    w: &[char],
    i: usize,
    spelling: &Spelling,
    syl: &Syllables,
    t: &Table<K::S>,
    f: &mut impl FnMut(K),
) {
    let (s, k, kn) = (&t.s, &t.k, &t.kn);
    let j = i + WINDOW;
    f(K::head(Head::Bias));
    let window = part(K::head(Head::Window), t);
    for a in 0..=WINDOW {
        let mut key = all(window.clone(), &s[j - a..j]).sep(t.under);
        for b in 0..=WINDOW - a {
            if b > 0 {
                key = key.put(s[j + b]);
            }
            if a + b > 0 {
                f(key.clone());
            }
        }
    }
    for (h, x) in [(Head::Kind, k), (Head::Class, kn)] {
        for (a, b) in [(1, 0), (0, 1), (1, 1), (2, 0), (0, 2)] {
            f(around(part(K::head(h), t), t, &x[j - a..j], &x[j + 1..j + 1 + b]));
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
    t: &Table<K::S>,
    f: &mut impl FnMut(K),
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
    f(pos(part(around(context.clone(), t, l, &[]), t)));
    f(pos(part(around(context.clone(), t, &[], r), t)));
    f(pos(part(around(context, t, l, r), t)));
    if spelling.vowel_letters.contains(&w[i]) {
        let k = part(part(K::head(Head::StressedSyllableType), t).put(t.types[n]), t).int(t, (n == last) as i64);
        f(part(k, t).int(t, (d == 0) as i64));
        if d == 0 {
            f(part(part(K::head(Head::StressedVowel), t).put(t.s[j]), t).int(t, (last - n).min(3) as i64));
        }
    }
}
