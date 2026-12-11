//! The reading of one word, from the raw string to its phones. Language::reading lists the steps. The reading is the
//! labels in order, with ˈ before the onset of the stressed syllable if the language has lexical stress (features.rs
//! Stress).

use crate::compounds::Compounds;
use crate::context::{Action, Context, Gap, Prev};
use crate::crf::{Crf, Reading};
use crate::dist::{Dist, Fast, Mode, Spread};
use crate::features::Stress;
use crate::text::{CAPS, Packed, is_edge_apostrophe, is_hyphen, is_letter, joiner};
use rustc_hash::{FxHashMap, FxHashSet};
use unicode_normalization::UnicodeNormalization;
use unicode_script::Script;

pub type Ending = (String, Vec<(Packed, Vec<String>)>);

pub(crate) const STRESS: &str = "ˈ";

/// One loaded model: the CRF, the optional segmenter and the lookup tables.
pub struct Language {
    pub exceptions: FxHashMap<String, Packed>,
    /// The keys of exceptions that are chains of dotted pieces (z.B., e.g., a.m.) or end in a degree sign (N°),
    /// for the scanner (text.rs scan and chains).
    pub chain_keys: FxHashSet<String>,
    /// A chain key in capitals to the key with the fewest capitals.
    pub chain_caps: FxHashMap<String, String>,
    /// The same for the keys with one dot at their end (MR. to Mr., BZW. to bzw.).
    pub dotted_caps: FxHashMap<String, String>,
    pub letter_names: FxHashMap<char, Vec<String>>,
    /// Clitic to its phones (load.rs File::clitics).
    pub clitics: FxHashMap<String, Packed>,
    /// The endings of the model file (load.rs File::endings), longest first, each with its forms and the last phones
    /// of the hosts each form follows (see ending).
    pub endings: Vec<Ending>,
    /// Whether a hyphen word with a single capital as its first part keeps the stress of that letter (X-Men).
    pub stress_letter: bool,
    /// Whether a lower-case consonant letter as the first or last part of a hyphen word reads by its name (x-axis).
    pub spell_lone_consonants: bool,
    pub spell_close_unstressed: bool,
    pub spell_double_after_stress: bool,
    /// Whether a hyphen word takes the sounds of its parts and the stress of the part its whole reading stresses.
    pub read_apart: bool,
    /// Whether a hyphen word with a part that the exception list holds with a stress is read part by part.
    pub read_apart_listed: bool,
    /// Endings after a Roman numeral that keep it a numeral (French XIXe, Ier).
    pub roman_endings: Vec<String>,
    /// Letter sequences that the model reads as another sequence, longest first (Spanish ff of Affleck as f).
    pub respell: Vec<(String, String)>,
    /// Marks after which a run is an ending, not a word (French · of inclusive writing).
    pub ending_marks: Vec<char>,
    /// A mark and the ending after it that join a word, the mark dropped before it is read (German Kolleg*innen,
    /// eine:n, see joined).
    pub joined_endings: Vec<String>,
    /// The joined endings that also join where lower-case letters follow them, inside a compound (German
    /// Täter*innenschutz).
    pub joined_middles: Vec<String>,
    /// The Unicode scripts of the alphabet, whose letters the language reads (text.rs scan).
    pub scripts: FxHashSet<Script>,
    /// Lower-case letter outside the alphabet to the letters it is read as, where NFKD gives none or the wrong ones
    /// (ł to l, č to tsch).
    pub transliteration: FxHashMap<char, String>,
    /// Frequent words of 3 or 4 letters, read as words also in capitals (SEHR, JUST), not spelled.
    pub short_words: FxHashSet<String>,
    /// A dotted exception key without its dots, to that key (zB to z.B., bzw to bzw.). Which keys qualify is in
    /// load.rs language.
    pub dotless: FxHashMap<String, String>,
    /// An exception key of letters in mixed case with a capital after its first letter, in capitals, to that key (AFD
    /// to AfD), for a line in capitals.
    pub mixed: FxHashMap<String, String>,
    pub context: Context,
    pub crf: Crf,
    pub compounds: Option<Compounds>,
    pub stress_onsets: FxHashSet<Vec<String>>,
}

/// w with its first letter lower-cased, if that letter is a capital (E.g. to e.g., Ca. to ca., Z.B. at the start of a
/// sentence to z.B.), else None.
pub(crate) fn lower_first(w: &str) -> Option<String> {
    let mut cs = w.chars();
    let first = cs.next().filter(|c| c.is_uppercase())?;
    Some(first.to_lowercase().chain(cs).collect())
}

/// Flatten labels into phones and insert ˈ before the onset of the first vowel phone of the label of letter stress.
/// No mark when stress is None or that label has no vowel phone.
pub fn add_stress_mark(
    labels: &[&[Box<str>]],
    letters: &[char],
    stress: Option<usize>,
    stress_onsets: &FxHashSet<Vec<String>>,
    vowels: &FxHashSet<String>,
) -> Vec<String> {
    let mut flat: Vec<String> = vec![];
    let (mut at, mut lo) = (None, 0);
    for (i, ph) in labels.iter().enumerate() {
        if Some(i) == stress {
            at = ph.iter().position(|p| vowels.contains(&**p)).map(|k| flat.len() + k);
        }
        // A hyphen among letters starts a word, so the onset never reaches across it (check-in tʃɛkˈɪn).
        if at.is_none() && letters.get(i).is_some_and(|&c| is_hyphen(c)) {
            lo = flat.len();
        }
        flat.extend(ph.iter().map(|x| x.to_string()));
    }
    let Some(at) = at else { return flat };
    flat.insert(onset(&flat, at, lo, stress_onsets, vowels), STRESS.to_string());
    flat
}

fn onset(
    flat: &[String],
    at: usize,
    lo: usize,
    stress_onsets: &FxHashSet<Vec<String>>,
    vowels: &FxHashSet<String>,
) -> usize {
    let mut k = at;
    while k > lo && !vowels.contains(&flat[k - 1]) {
        k -= 1;
    }
    // The mark goes before the longest run of consonant phones right before the vowel that is in stress_onsets, else
    // right before the vowel. If only consonants precede the vowel in the word, it goes at the start.
    if k == lo { lo } else { (k..at).find(|&q| stress_onsets.contains(&flat[q..at])).unwrap_or(at) }
}

impl Language {
    /// w in the model's normalization form (features.rs Form) without joiners (text::joiner), with the apostrophes ’ ‘
    /// ʼ and the accents ´ ` typed for one as ', and the hyphens U+2010 and U+2011 as -.
    pub(crate) fn straight(&self, w: &str) -> String {
        self.crf
            .spelling
            .form
            .apply(w)
            .chars()
            .filter(|&c| !joiner(c))
            .map(|c| match c {
                c if is_edge_apostrophe(c) => '\'',
                c if is_hyphen(c) => '-',
                _ => c,
            })
            .collect()
    }

    /// The exception entry of w as written, else of w lower-cased.
    fn entry(&self, w: &str) -> Option<&Packed> {
        self.exceptions.get(w).or_else(|| self.exceptions.get(&w.to_lowercase()))
    }

    /// Map each character into the alphabet and keep its case. A character whose lower case is one letter of the
    /// alphabet stays as written. Otherwise each lower-case character becomes its letters in transliteration (ł to l,
    /// œ to oe), else its NFKD decomposition (é to e, ﬁ to fi, º to o), with the letters outside the alphabet dropped.
    pub(crate) fn transliterate(&self, word: &str) -> String {
        let abc = &self.crf.index;
        let mut out = String::new();
        for u in word.chars() {
            let l = u.to_lowercase();
            if l.len() == 1 && abc.contains_key(&l.clone().next().unwrap()) {
                out.push(u);
                continue;
            }
            for c in l {
                match self.transliteration.get(&c) {
                    Some(t) => out.extend(t.chars().filter(|x| abc.contains_key(x))),
                    None => out.extend(c.nfkd().filter(|x| abc.contains_key(x))),
                }
            }
        }
        out
    }

    /// Whether one of joined_endings starts at byte j of s after a stem of two or more letters (Kolleg*innen, eine:n,
    /// not m:n). No letter follows it, except lower-case letters after one of joined_middles (Täter*innenschutz).
    pub fn joined(&self, s: &str, j: usize) -> bool {
        let stem = &s[s[..j].trim_end_matches(char::is_alphabetic).len()..j];
        stem.chars().nth(1).is_some()
            && self.joined_endings.iter().any(|e| {
                s[j..].strip_prefix(e.as_str()).is_some_and(|r| {
                    !r.starts_with(is_letter) || r.starts_with(char::is_lowercase) && self.joined_middles.contains(e)
                })
            })
    }

    /// Whether the reading of the cache key raw, if it has one, takes in the dot at its end: the dot of a chain
    /// (z.B., F.B.I.) or of an exception key with one dot at its end (Dr., usw., sr. as Sr., BZW. on a line in
    /// capitals). Such a dot ends no sentence by itself (text.rs chunk). A key held without its dot (en Mr) does not
    /// take it, because a noun such as Lkw also ends sentences.
    pub(crate) fn takes_dot(&self, raw: &str) -> bool {
        let Some(w) = raw.strip_suffix('.') else { return false };
        let w = w.trim_start_matches(|c: char| {
            c == CAPS || c == '.' || c.is_whitespace() || matches!(c, '/' | '·' | '°') || is_edge_apostrophe(c)
        });
        if w.contains('.') {
            return true;
        }
        let key = format!("{}.", self.straight(w));
        self.exceptions.contains_key(&key)
            || self.swapped(&key).is_some_and(|k| self.exceptions.contains_key(&k))
            || raw.starts_with(CAPS) && self.dotted_caps.contains_key(&key.to_uppercase())
    }

    /// The key k of two or more letters and a dot with the case of its first letter swapped: lower-cased (E.g. to e.g.),
    /// or upper-cased if k has no vowel letter (sr. to Sr., but not so. to So., which is also a word), else None.
    fn swapped(&self, k: &str) -> Option<String> {
        let letters = k.strip_suffix('.').unwrap_or(k);
        letters.chars().nth(1)?;
        if let Some(x) = lower_first(k) {
            return Some(x);
        }
        let vowel = letters.to_lowercase().chars().any(|c| self.crf.spelling.vowel_letters.contains(&c));
        let mut cs = k.chars();
        let first = cs.next().filter(|c| c.is_lowercase() && !vowel)?;
        Some(first.to_uppercase().chain(cs).collect())
    }

    /// Whether w, two capitals, is spelled although the exception list holds it in lower case: where the language
    /// marks stress and the list holds w only in lower case, as an unstressed word (Italian AI, not the preposition ai,
    /// English IT), and w is no Roman numeral (VI). text.rs scan reads such a word as on a line in capitals, so as that
    /// word, next to another word in capitals (CAPO DI LEUCA).
    pub(crate) fn spelled_caps(&self, w: &str) -> bool {
        let mut cs = w.chars();
        cs.next().is_some_and(char::is_uppercase)
            && cs.next().is_some_and(char::is_uppercase)
            && cs.next().is_none()
            && self.crf.spelling.stress == Stress::Lexical
            && !self.exceptions.contains_key(w)
            && self.exceptions.get(&w.to_lowercase()).is_some_and(|x| !x.phones().contains(&STRESS))
            && !self.numeral(w)
    }

    /// Read one word. raw is a cache key (text.rs Token::key), so it may carry dots and marks.
    pub fn word(&self, raw: &str) -> Packed {
        self.reading(&Fast, raw)
    }

    /// The n most probable readings of a word as word reads it, with their probabilities (dist.rs).
    pub fn spread(&self, raw: &str, n: usize) -> Dist {
        self.reading(&Spread(n), raw)
    }

    /// Read one word in mode m (dist.rs). The steps run in code order, and the first that applies returns.
    fn reading<M: Mode>(&self, m: &M, raw: &str) -> M::R {
        // Drop joiners and the mark of a joined ending (joined). Another mark stays, so the exception list does not
        // match through it, and the CRF skips it (Haus:tür).
        let drop = |&(j, c): &(usize, char)| joiner(c) || self.joined(raw, j);
        if raw.char_indices().any(|x| drop(&x)) {
            return self.reading(m, &raw.char_indices().filter(|x| !drop(x)).map(|x| x.1).collect::<String>());
        }
        // A chain by its entry (z.B., e.g., E.g., on a line in capitals in any case, text.rs chains).
        let chain: String = raw.strip_prefix(CAPS).unwrap_or(raw).chars().filter(|c| !c.is_whitespace()).collect();
        let line = raw.starts_with(CAPS).then(|| chain.to_uppercase());
        if let Some(x) = self
            .chain_keys
            .get(&chain)
            .or_else(|| lower_first(&chain).and_then(|c| self.chain_keys.get(&c)))
            .or_else(|| line.and_then(|c| self.chain_caps.get(&c)))
        {
            return m.sure(self.exceptions[x].clone());
        }
        // A merged chain of single capitals that the list does not hold (F.B.I., J.R.R., text.rs chains) is spelled,
        // else read as the word its letters make without the dots (N.A.S.A. as NASA).
        let pieces: Vec<&str> = chain.strip_suffix('.').unwrap_or(".").split('.').collect();
        if pieces.len() >= 2 && pieces.iter().all(|p| p.chars().count() == 1 && p.chars().all(char::is_uppercase)) {
            let letters = pieces.concat();
            return match self.spell(&letters, 2) {
                Some(x) => m.sure(x),
                None => self.reading(m, &letters),
            };
        }
        if let Some(w) = raw.strip_prefix(CAPS) {
            return self.caps_line(m, w);
        }
        let edge = |c: &char| is_edge_apostrophe(*c) || is_hyphen(*c);
        // A unit symbol, its key after whitespace, /, · or °.
        if let Some(c) = raw.chars().next().filter(|c| c.is_whitespace() || matches!(c, '/' | '·' | '°')) {
            let w = &raw[c.len_utf8()..];
            let bare = w.strip_suffix('.').unwrap_or(w);
            let written = self.straight(bare);
            // Two or three letters without a vowel letter (250 ml), counted in the model's form, read by word if the
            // exception list holds them (also as a dotless form, 5 pm) or they have a capital, else empty.
            if written.chars().count() > 1 {
                let held =
                    [self.straight(w), written].iter().any(|k| self.entry(k).is_some() || self.dotless.contains_key(k));
                let symbol = !held
                    && !bare.chars().any(char::is_uppercase)
                    && !self
                        .transliterate(bare)
                        .to_lowercase()
                        .chars()
                        .any(|c| self.crf.spelling.vowel_letters.contains(&c));
                return if symbol { m.sure(Packed::new(&[])) } else { self.reading(m, w) };
            }
            // One letter reads its entry, after whitespace first with its dot (1990 p. 45), else empty.
            let dotted = c.is_whitespace().then(|| self.straight(w));
            let keys = [written.clone(), written.to_lowercase()];
            return m.sure(
                dotted
                    .iter()
                    .chain(&keys)
                    .find_map(|k| self.exceptions.get(k))
                    .cloned()
                    .unwrap_or_else(|| Packed::new(&[])),
            );
        }
        let (lead, trail) = (raw.chars().next().filter(edge), raw.chars().next_back().filter(edge));
        if lead.is_some() || trail.is_some() {
            return self.edged(m, raw, lead, trail);
        }
        let core = raw.strip_prefix('.').unwrap_or(raw);
        let (word, after) = core.split_once('.').unwrap_or((core, ""));
        let written = self.straight(word);
        let n = written.chars().count();
        let (chained, dotted) = ((raw.starts_with('.') || !after.is_empty()) && n <= 2, core.len() > word.len());
        // In a dotted chain (z.B., U.S.) one letter reads empty, two letters only by the exception list.
        if chained && n < 2 {
            return m.sure(Packed::new(&[]));
        }
        // The exception list with a trailing dot (usw., M.), also with the case of its first letter swapped (E.g.,
        // sr. as Sr.).
        if dotted && after.is_empty() {
            let key = format!("{written}.");
            if let Some(x) =
                self.exceptions.get(&key).or_else(|| self.swapped(&key).and_then(|k| self.exceptions.get(&k)))
            {
                return m.sure(x.clone());
            }
        }
        // A single capital before a dot by its letter name (Robert A. Heinlein, José Y. Pérez), not by the entry of its
        // lower case.
        if dotted
            && n == 1
            && written.chars().all(char::is_uppercase)
            && let Some(x) = self.spell(&written, 1)
        {
            return m.sure(x);
        }
        let normal = self.transliterate(&written);
        let lower = normal.to_lowercase();
        // Two capitals held only as an unstressed lower-case word are spelled (spelled_caps: AI).
        if self.spelled_caps(&written)
            && let Some(x) = self.spell(&written, 2)
        {
            return m.sure(x);
        }
        // The exception list as written, lower-cased and transliterated.
        for key in [&written, &written.to_lowercase(), &normal, &lower] {
            if let Some(x) = self.exceptions.get(key) {
                return m.sure(x.clone());
            }
        }
        // The dotted entry of a word written without its dots (zB, bzw), also with the case of its first letter swapped
        // in lower case (sr as Sr.) if it has no vowel letter.
        let vowel = lower.chars().any(|c| self.crf.spelling.vowel_letters.contains(&c));
        if !dotted
            && let Some(k) = self.dotless.get(&written).or_else(|| {
                let lower = !vowel && written.starts_with(char::is_lowercase);
                let swapped = lower.then(|| self.swapped(&format!("{written}."))).flatten()?;
                self.dotless.get(swapped.strip_suffix('.').unwrap_or(&swapped))
            })
        {
            return m.sure(self.exceptions[k].clone());
        }
        if self.numeral(&written) {
            return m.sure(Packed::new(&[]));
        }
        if let Some(w) = self.collapse(&written) {
            return self.reading(m, &w);
        }
        if !chained && let Some(x) = self.ending(m, &written) {
            return x;
        }
        let capitals = written.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase);
        let capital = |c: Option<char>| c.is_some_and(char::is_uppercase);
        // A word without a vowel letter that starts and ends with a capital is spelled, also in mixed case (KfW).
        if !chained
            && !vowel
            && capital(written.chars().next())
            && capital(written.chars().next_back())
            && let Some(x) = self.spell(&written.to_uppercase(), 2)
        {
            return m.sure(x);
        }
        // A chain piece not held, or a dotted word without a vowel letter that is not all capitals (bzw., Dr.).
        if chained || dotted && !vowel && !capitals {
            return m.sure(Packed::new(&[]));
        }
        // One letter by its name, an abbreviation by the names of its letters, then a clitic split.
        if n == 1 {
            let upper = written.to_uppercase();
            if let Some(x) = self.spell(&upper, 1).filter(|_| upper.chars().count() == 1) {
                return m.sure(x);
            }
        }
        if let Some(x) = self.spell(&written, 2) {
            return m.sure(x);
        }
        if let Some(x) = self.clitic(m, &normal) {
            return x;
        }
        // A run of capitals after a lower-case letter is split off as a hyphen part, written U+2011 (BundID-Konto,
        // MotoGP, but iPhone, BioNTech), when it ends the word or a hyphen ending or a plural s follows.
        let letters: Vec<char> = written.chars().collect();
        let run_end = |i: usize| letters[i..].iter().position(|c| !c.is_uppercase()).map_or(letters.len(), |k| i + k);
        let vowel_before = |i: usize| {
            letters[..i].iter().flat_map(|c| c.to_lowercase()).any(|c| self.crf.spelling.vowel_letters.contains(&c))
        };
        let rest = |i: usize| letters[run_end(i)..].iter().collect::<String>();
        let run_at = |i: usize| {
            letters[i - 1].is_lowercase()
                && letters[i].is_uppercase()
                && letters[i + 1].is_uppercase()
                && (rest(i).is_empty()
                    || rest(i).starts_with(is_hyphen)
                    || self.endings.iter().any(|e| e.0 == self.straight(&rest(i))))
        };
        // A single lower-case consonant letter before such a run is spelled with it if the two make an abbreviation
        // that spell accepts (mRNA-Impfstoff as MRNA-Impfstoff, tRNAs, but sEXO, iOS).
        if letters.len() > 2 && !vowel_before(1) && run_at(1) {
            let run = letters[..run_end(1)].iter().collect::<String>().to_uppercase();
            if self.spell(&run, 2).is_some() {
                return self.reading(m, &format!("{run}{}", rest(1)));
            }
        }
        if let Some(i) = (2..letters.len().saturating_sub(1))
            .find(|&i| letters[i - 2].is_alphabetic() && vowel_before(i) && run_at(i))
        {
            return self.reading(
                m,
                &format!(
                    "{}\u{2011}{}",
                    letters[..i].iter().collect::<String>(),
                    letters[i..].iter().collect::<String>()
                ),
            );
        }
        // A hyphen word is read part by part if a part is an abbreviation (SPD-Politiker, X-Men, AfD-Chef, USB-C), a
        // single capital the exception list does not hold (Vitamin-D-Mangel, but Dial-A-Song), with
        // spell_lone_consonants a first or last lower-case consonant letter (x-axis, d-Dur), or with read_apart_listed
        // a part the exception list holds with a stress (Corona-App).
        let parts: Vec<&str> = written.split(is_hyphen).collect();
        let no_vowel = |p: &str| {
            !self.transliterate(p).to_lowercase().chars().any(|c| self.crf.spelling.vowel_letters.contains(&c))
        };
        let listed_caps = |p: &str| {
            p.chars().filter(|c| c.is_uppercase()).count() > 1 && self.exceptions.contains_key(p)
                || p.chars().any(char::is_uppercase) && no_vowel(p) && self.entry(p).is_some()
        };
        let named = |i: usize, p: &str| {
            let edge = i == 0 || i == parts.len() - 1;
            let capital = p.chars().count() == 1 && p.chars().all(char::is_uppercase) && self.entry(p).is_none();
            self.spell(
                &if edge
                    && self.spell_lone_consonants
                    && p.chars().count() == 1
                    && p.to_uppercase().chars().count() == 1
                    && no_vowel(p)
                {
                    p.to_uppercase()
                } else {
                    p.to_string()
                },
                if edge || capital { 1 } else { 2 },
            )
        };
        let held = |p: &str| self.read_apart_listed && self.entry(p).is_some_and(|x| x.phones().contains(&STRESS));
        let edge_part = |i: usize, p: &str| {
            listed_caps(p)
                || held(p)
                || named(i, p).is_some()
                || i == parts.len() - 1 && p.chars().take(2).all(char::is_uppercase) && self.ending(&Fast, p).is_some()
        };
        if parts.len() > 1 && parts.iter().enumerate().any(|(i, p)| edge_part(i, p)) {
            // The longest run of leading parts held as one word reads by that entry (E-Mail of E-Mail-Adresse).
            let (k, mut read) = (2..parts.len())
                .rev()
                .find_map(|k| self.entry(&parts[..k].join("-")).map(|x| (k, vec![m.sure(x.clone())])))
                .unwrap_or((0, vec![]));
            read.extend(parts[k..].iter().enumerate().map(|(j, p)| {
                named(k + j, p)
                    .filter(|_| p.chars().count() == 1)
                    .or_else(|| self.exceptions.get(*p).cloned())
                    .or_else(|| self.spell(p, 1))
                    .map_or_else(|| self.reading(m, p), |x| m.sure(x))
            }));
            if read.iter().all(|r| !m.pick(r).is_empty()) {
                let letter =
                    self.stress_letter && k == 0 && parts[0].chars().count() == 1 && named(0, parts[0]).is_some();
                let first = letter || self.compounds.as_ref().is_some_and(|c| c.stress_first);
                if let Some(x) = m.push(&read, |x| Some(self.join_with(x, first))) {
                    return x;
                }
            }
        }
        // Else the CRF and the segmenter read the lower-cased word, respelled first (^ marks the start of a word or
        // hyphen part, $ its end).
        let single = self.respell.iter().fold(written.to_lowercase(), |w, (a, b)| {
            // A rule that matches nowhere leaves w as it is, without a copy.
            let hit = match (a.strip_prefix('^'), a.strip_suffix('$')) {
                (Some(start), _) => w.split('-').any(|p| p.starts_with(start)),
                (_, Some(end)) => w.split('-').any(|p| p.ends_with(end)),
                _ => w.contains(a.as_str()),
            };
            if !hit {
                return w;
            }
            match (a.strip_prefix('^'), a.strip_suffix('$')) {
                (Some(start), _) => w
                    .split('-')
                    .map(|p| p.strip_prefix(start).map_or(p.to_string(), |t| format!("{b}{t}")))
                    .collect::<Vec<_>>()
                    .join("-"),
                (_, Some(end)) => w
                    .split('-')
                    .map(|p| p.strip_suffix(end).map_or(p.to_string(), |h| format!("{h}{b}")))
                    .collect::<Vec<_>>()
                    .join("-"),
                _ => w.replace(a.as_str(), b),
            }
        });
        let chars: Vec<char> = self.transliterate(&single).chars().collect();
        let reading = m.crf(self, &chars);
        let voiced = || {
            !chars.is_empty()
                && chars.iter().all(|c| self.crf.index.contains_key(c))
                && self
                    .crf
                    .best_labels(&chars)
                    .labels
                    .iter()
                    .any(|l| l.first().is_some_and(|p| self.crf.spelling.vowel(p)))
        };
        // Two or more letters without a vowel letter, not all capitals, and no letter read as a vowel: in lower case
        // or with only its first letter a capital an abbreviation, spelled (Pd, Pnrr, ndr), else a symbol, which reads
        // empty (pH, kWh). A word with an h is an interjection or a unit (hmm, shh, Hz) and reads empty too. A unit
        // symbol after a number does not come here (see the unit step above).
        if n > 1 && !vowel && !capitals && !voiced() {
            let plain = written.chars().skip(1).all(char::is_lowercase) && !lower.contains('h');
            return m.sure(
                plain.then(|| self.spell(&written.to_uppercase(), 2)).flatten().unwrap_or_else(|| Packed::new(&[])),
            );
        }
        // With read_apart a hyphen word whose parts have two or more letters takes the phones of its parts, each read
        // alone, and the ˈ of the part the whole reading stresses, else that of join (app-store æpˈstɔɹ). A word split
        // at a run of capitals, or written with U+2011, is read whole (AutoCAD).
        if self.read_apart
            && !raw.contains('\u{2011}')
            && parts.len() > 1
            && parts.iter().all(|p| p.chars().count() > 1)
        {
            let mut all = vec![reading];
            all.extend(single.split('-').map(|p| m.crf(self, &self.transliterate(p).chars().collect::<Vec<_>>())));
            let joined = m.push(&all, |x| {
                let (whole, read) = (x[0].phones(), &x[1..]);
                let vowels = |r: &[&str]| r.iter().filter(|p| self.crf.spelling.vowel(p)).count();
                let sizes: Vec<usize> = read.iter().map(|r| vowels(&r.phones())).collect();
                let at = whole
                    .iter()
                    .position(|p| *p == STRESS)
                    .map(|i| vowels(&whole[..i]))
                    .filter(|_| sizes.iter().sum::<usize>() == vowels(&whole));
                let keep = at
                    .and_then(|v| {
                        sizes
                            .iter()
                            .scan(0, |s, n| {
                                *s += n;
                                Some(*s)
                            })
                            .position(|s| v < s)
                    })
                    .filter(|&k| read[k].phones().contains(&STRESS));
                Some(match keep {
                    Some(k) => self.join_at(read, Some(k)),
                    None => self.join(read),
                })
            });
            return joined.unwrap_or_else(|| m.sure(Packed::new(&[])));
        }
        reading
    }

    /// Read a raw word whose first or last character, lead or trail, is an apostrophe or a hyphen (text.rs Token::key).
    /// A raw word of nothing but such characters reads empty.
    fn edged<M: Mode>(&self, m: &M, raw: &str, lead: Option<char>, trail: Option<char>) -> M::R {
        let (a, b) = (lead.map_or(0, char::len_utf8), raw.len() - trail.map_or(0, char::len_utf8));
        if a >= b {
            return m.sure(Packed::new(&[]));
        }
        // The exception list with the word up to its first dot, without a leading dot, as written and lower-cased
        // ('em, 'n').
        let core = raw.strip_prefix('.').unwrap_or(raw);
        let written = self.straight(core.split_once('.').map_or(core, |x| x.0));
        let lower = written.to_lowercase();
        if let Some(x) = self.entry(&written) {
            return m.sure(x.clone());
        }
        let hyphen = |c: Option<char>| c.is_some_and(is_hyphen);
        // A word that ends in an apostrophe and is a clitic reads as that clitic (qu' before a quote mark).
        if trail.is_some()
            && !hyphen(trail)
            && let Some(c) = self.clitics.get(&lower)
        {
            return m.sure(c.clone());
        }
        // A single letter beside an apostrophe, or two lower-case letters without a vowel letter after one, is a
        // clitic piece or a word in quotes. It reads by its entry (‘A), else by its name if it is a single capital
        // after an apostrophe or a letter between two ('K', 'q'), else by the model, not as a symbol ('s, ’n’, ´ll,
        // L´). A quoted abbreviation ('BP', 'Mr., 'U.S.') takes the usual path.
        let inner = &raw[a..b];
        let key = self.straight(inner.split('.').next().unwrap_or(inner));
        let core: Vec<char> = self.transliterate(&key).to_lowercase().chars().collect();
        let clitic_piece = lead.is_some()
            && trail.is_none()
            && core.len() == 2
            && key.chars().all(char::is_lowercase)
            && !core.iter().any(|c| self.crf.spelling.vowel_letters.contains(c));
        let chain = inner.split('.').nth(1).is_some_and(|x| !x.is_empty());
        let piece = (core.len() == 1 || clitic_piece) && !chain;
        if !hyphen(lead) && !hyphen(trail) && piece {
            if let Some(x) = self.entry(&key) {
                return m.sure(x.clone());
            }
            if let Some(x) = self
                .spell(&if trail.is_some() { key.to_uppercase() } else { key.clone() }, 1)
                .filter(|_| lead.is_some() && core.len() == 1)
            {
                return m.sure(x);
            }
            return m.crf(self, &core);
        }
        // A hyphen part that spell accepts reads by its letter names, even a single capital (F of F-16).
        if (hyphen(lead) || hyphen(trail))
            && let Some(x) = self.spell(inner.split('.').next().unwrap_or(inner), 1)
        {
            return m.sure(x);
        }
        self.reading(m, inner)
    }

    /// Read a word in capitals on a line in capitals (text.rs mark_capitals) as an ordinary word: put it in the case
    /// the exception list holds and read that with word.
    fn caps_line<M: Mode>(&self, m: &M, w: &str) -> M::R {
        let bare = self.straight(w.trim_matches(|c: char| !c.is_alphanumeric()));
        let lower = bare.to_lowercase();
        let word = self.exceptions.contains_key(&lower) || self.short_words.contains(&lower);
        // A Roman numeral or a range of them reads empty, also with an ending of roman_endings in capitals (XIXE)
        // unless the word in lower case is held or frequent (VIE).
        let ordinal = !word
            && self
                .roman_endings
                .iter()
                .any(|e| bare.strip_suffix(&e.to_uppercase()).is_some_and(|b| self.roman(&format!("{b}{e}"))));
        if self.numeral(&bare) || ordinal {
            return m.sure(Packed::new(&[]));
        }
        let held = |k: &str| self.exceptions.contains_key(k);
        let title =
            |s: &str| s.chars().take(1).flat_map(char::to_uppercase).chain(s.chars().skip(1)).collect::<String>();
        // A word with a dot at its end whose key the exception list holds in another case, or without its dot with a
        // capital first letter, reads that entry (BZW. as bzw., MR. as Mr), unless the word without its dot is held or
        // frequent (NO.).
        if w.ends_with('.') && !word {
            if let Some(k) = self.dotted_caps.get(&w.to_uppercase()) {
                return m.sure(self.exceptions[k].clone());
            }
            if !bare.contains(is_hyphen) && held(&title(&lower)) {
                return self.reading(m, &format!("{}.", title(&lower)));
            }
        }
        // A hyphen word whose leading parts (two or more, up to the first dot) the exception list holds as written,
        // lower-cased, with a capital first letter or a capital on each part reads in that form (E-MAIL as E-Mail,
        // E-MAIL-ADRESSE, KNOW-HOW as Know-how, ITU-T).
        let (key, dot) = w.split_at(w.find('.').unwrap_or(w.len()));
        if key.contains(is_hyphen) {
            let lower = key.to_lowercase();
            let each = lower.split(is_hyphen).map(title).collect::<Vec<_>>().join("-");
            let forms = [key.to_string(), lower.clone(), title(&lower), each];
            let n = key.split(is_hyphen).count();
            let lead = |f: &String, k: usize| f.split(is_hyphen).take(k).collect::<Vec<_>>().join("-");
            if let Some(f) = (2..=n)
                .rev()
                .find_map(|k| forms.iter().find(|f| held(&lead(f, k))).filter(|f| *f != key || !held(&lead(&lower, k))))
            {
                return self.reading(m, &format!("{f}{dot}"));
            }
        }
        // form writes the first run of letters of a piece in the case the exception list holds: as written if only that
        // form is held (USA, l'UE, but IT, US and WHO read as it, us and who), else lower case if held, else with a
        // capital first letter if held (Apple), else in the mixed case held (AFD as AfD), else lower case.
        let form = |out: &mut String, p: &str| {
            let start = p.find(char::is_alphanumeric).unwrap_or(p.len());
            let end = p[start..].find(|c: char| !c.is_alphanumeric()).map_or(p.len(), |k| start + k);
            let key = &p[start..end];
            let lower = key.to_lowercase();
            let title = title(&lower);
            out.push_str(&p[..start]);
            out.push_str(match () {
                _ if held(key) && !held(&lower) => key,
                _ if !held(&lower) && held(&title) => &title,
                _ if !held(&lower) && self.mixed.contains_key(key) => &self.mixed[key],
                _ => &lower,
            });
            out.push_str(&p[end..]);
        };
        let mut out = String::with_capacity(w.len());
        for (i, part) in w.split(is_hyphen).enumerate() {
            if i > 0 {
                out.push('-');
            }
            // A part without a vowel letter stays in capitals and is spelled (SPD). A part with one is cut at its
            // apostrophes into pieces for form.
            if !self.transliterate(part).to_lowercase().chars().any(|c| self.crf.spelling.vowel_letters.contains(&c)) {
                out.push_str(part);
                continue;
            }
            let mut at = 0;
            for (k, a) in part.match_indices(is_edge_apostrophe) {
                form(&mut out, &part[at..k]);
                out.push_str(a);
                at = k + a.len();
            }
            form(&mut out, &part[at..]);
        }
        self.reading(m, &out)
    }

    /// w with each run of four or more equal letters, and a run of three equal lower-case letters at its end,
    /// shortened (sooo, nooo, AMEEEEN, reallyyyy): to two letters if the exception list or short_words holds that
    /// form, else to one. None if w has no such run.
    fn collapse(&self, w: &str) -> Option<String> {
        let cs: Vec<char> = w.chars().collect();
        let runs: Vec<&[char]> = cs.chunk_by(|a, b| a == b).collect();
        let long = |i: usize, r: &[char]| {
            r[0].is_alphabetic() && (r.len() >= 4 || r.len() == 3 && i == runs.len() - 1 && r[0].is_lowercase())
        };
        if !runs.iter().enumerate().any(|(i, r)| long(i, r)) {
            return None;
        }
        let cut = |n: usize| {
            runs.iter().enumerate().flat_map(|(i, r)| &r[..if long(i, r) { n } else { r.len() }]).collect::<String>()
        };
        let two = cut(2).to_lowercase();
        Some(if self.exceptions.contains_key(&two) || self.short_words.contains(&two) { cut(2) } else { cut(1) })
    }

    /// Whether w is a Roman numeral (roman) or a hyphen range of them in which each part is a numeral or I, V or X
    /// and one part is a numeral (I-III, IV-VI).
    fn numeral(&self, w: &str) -> bool {
        let part = |p: &str| self.roman(p) || matches!(p, "I" | "V" | "X");
        self.roman(w)
            || w.contains(is_hyphen) && w.split(is_hyphen).all(part) && w.split(is_hyphen).any(|p| self.roman(p))
    }

    /// Whether w is a Roman numeral of I, V and X in standard form: 2 to 39 in two or more letters (II, XIV, XXXIX, not
    /// V or X), or 1 to 39 before an ending of roman_endings (French Ier, XIXe). L, C, D and M are left out, because
    /// abbreviations in capitals that are also numerals use them (CD, DC, MD, XL).
    fn roman(&self, w: &str) -> bool {
        let (base, suffix) = match self.roman_endings.iter().find(|e| w.len() > e.len() && w.ends_with(e.as_str())) {
            Some(e) => (&w[..w.len() - e.len()], true),
            None => (w, false),
        };
        let tens = base.len() - base.trim_start_matches('X').len();
        let ones = &base[tens..];
        tens <= 3
            && base.len() >= if suffix { 1 } else { 2 }
            && matches!(ones, "" | "I" | "II" | "III" | "IV" | "V" | "VI" | "VII" | "VIII" | "IX")
    }

    /// The reading of a word of capitals with an ending of the endings table (UK's juːˈkeɪz, LLMs ɛlɛlˈɛmz), or of a
    /// word with an ending with an apostrophe (Israel's ˈɪzɹiəlz, Putin's ˈpuːtənz), or None. The ending takes the
    /// form listed for the last phone of the host, else its default.
    fn ending<M: Mode>(&self, m: &M, written: &str) -> Option<M::R> {
        let (cut, letters, forms) = self.endings.iter().find_map(|(e, forms)| {
            let cut = written.len().checked_sub(e.len())?;
            if cut == 0 || !written.is_char_boundary(cut) {
                return None;
            }
            let tail = &written[cut..];
            let letters = e.chars().all(char::is_alphabetic);
            // An ending of letters (s) matches as written, so ITS is not split. One with an apostrophe matches in any
            // case (UK'S).
            let same = if letters { tail == e } else { tail.to_lowercase() == *e };
            same.then_some((cut, letters, forms))
        })?;
        let host = &written[..cut];
        // As and Is stay words.
        if letters && host.chars().count() < 2 {
            return None;
        }
        // A host of capitals reads by its entry as written, else by its letter names (spell, even a single capital).
        // Another host, only before an ending with an apostrophe, reads by its entry as written, else lower-cased,
        // else as a word, and only when that reading is stressed (not a weak form: a's, can's, it's).
        let h = if host.chars().all(char::is_uppercase) {
            m.sure(self.exceptions.get(host).cloned().or_else(|| self.spell(host, 1))?)
        } else if !letters {
            Some(self.entry(host).cloned().map_or_else(|| self.reading(m, host), |x| m.sure(x)))
                .filter(|h| m.pick(h).phones().contains(&STRESS))?
        } else {
            return None;
        };
        m.push(&[h], |x| {
            let last = x[0].phones().into_iter().rev().find(|p| *p != STRESS)?.to_string();
            let form = forms
                .iter()
                .find(|(_, after)| after.contains(&last))
                .or_else(|| forms.iter().find(|(_, after)| after.is_empty()))?;
            Some(self.join(&[x[0].clone(), form.0.clone()]))
        })
    }

    /// The reading of an ending with an apostrophe written apart from its host (Lockheed 's, it 's), whose cache key is
    /// key, after the word read prev: the form of the ending for the last phone of prev (see ending). A dot after the
    /// ending is not part of it (It was Lockheed 's.). None for any other key.
    pub(crate) fn detached(&self, key: &str, prev: &Packed) -> Option<&Packed> {
        if !key.starts_with(is_edge_apostrophe) {
            return None;
        }
        let key = self.straight(key.strip_suffix('.').unwrap_or(key)).to_lowercase();
        let forms = &self.endings.iter().find(|(e, _)| *e == key && e.starts_with('\''))?.1;
        let last = prev.phones().into_iter().rev().find(|p| *p != STRESS)?;
        forms
            .iter()
            .find(|(_, after)| after.iter().any(|a| a == last))
            .or_else(|| forms.iter().find(|(_, after)| after.is_empty()))
            .map(|f| &f.0)
    }

    /// The reading of a word with a clitic, or None. normal is the transliterated word, the clitic is matched in
    /// lower case. Host and rest are read with word, so they keep their exception entries and letter names.
    fn clitic<M: Mode>(&self, m: &M, normal: &str) -> Option<M::R> {
        // A proclitic up to the first apostrophe, then the reading of the rest (qu'un k ɛ̃).
        if let Some(i) = normal.find('\'').filter(|&i| i + 1 < normal.len())
            && let Some(c) = self.clitics.get(&normal[..=i].to_lowercase())
        {
            return m.push(&[self.reading(m, &normal[i + 1..])], |x| {
                let rest = &x[0];
                if rest.phones().first() != Some(&STRESS) {
                    return (!rest.is_empty()).then(|| self.join(&[c.clone(), rest.clone()]));
                }
                let mut flat: Vec<String> =
                    c.phones().into_iter().chain(rest.phones()[1..].iter().copied()).map(String::from).collect();
                let at = (c.phones().len()..flat.len()).find(|&q| self.crf.spelling.vowel(&flat[q]))?;
                let vowels = &self.crf.spelling.vowel_phones;
                flat.insert(onset(&flat, at, 0, &self.stress_onsets, vowels), STRESS.to_string());
                Some(Packed::new(&flat))
            });
        }
        // A hyphen word that is an enclitic without its hyphen (va t-il t i l).
        if normal.contains('-')
            && let Some(c) = self.clitics.get(&format!("-{}", normal.to_lowercase()))
        {
            return Some(m.sure(c.clone()));
        }
        // Else the host before the longest suffix from a hyphen that is an enclitic, then the clitic. None if the host
        // reads empty.
        let (i, c) = normal
            .match_indices('-')
            .filter(|&(i, _)| i > 0)
            .find_map(|(i, _)| self.clitics.get(&normal[i..].to_lowercase()).map(|c| (i, c)))?;
        let (key, host) = (&normal[..i], self.reading(m, &normal[..i]));
        if m.pick(&host).is_empty() {
            return None;
        }
        // When a context rule of the hyphen gap fires, the host takes its form (est-il ɛ t i l), or host and clitic
        // their phones of a pair map (Portuguese diz-se ˈdʒisi).
        m.push(&[host], |x| {
            let (mut host, mut clitic) = (x[0].clone(), c.clone());
            let mut form = false;
            match self.context.decide(
                Prev::Other,
                self.bits(key, &host).0,
                Some(self.bits(&normal[i + 1..], c).1),
                false,
                Gap::Hyphen,
            ) {
                Some(Action::Form(k)) => {
                    host = self.take(key, &host, k).apply(&host);
                    form = true;
                }
                Some(Action::Pair(k)) => {
                    let pair = Context::edge(&host, true).zip(Context::edge(c, false));
                    if let Some((a, b)) = pair.and_then(|(p, q)| self.context.pairs[k].get(&format!("{p} {q}")))
                        && let Some(h) = Context::rewrite(&host, a, true)
                        && let Some(t) = Context::rewrite(c, b, false)
                    {
                        (host, clitic) = (h, t);
                    }
                }
                _ => {}
            }
            if let Some(h) = self.kept_before_ending(key, &x[0], &host, form, &normal[i..], &clitic) {
                return Some(self.join(&[h, clitic]));
            }
            let kept = self.kept_vowel(key, &host, &normal[i..], &clitic);
            Some(self.join(&[host, kept, clitic]))
        })
    }

    /// The host before its enclitic with the vowel of its last vowel letter, when the letters after that vowel letter
    /// are a silent ending (French semblent-ils sɑ̃blətil, restent-elles ʁɛstətɛl), or None. The model must read the
    /// vowel letter and the ending silent in the host alone, base (the host as read) must end in two consonant phones,
    /// and a consonant must follow: the liaison phone the form of a context rule adds (semblent-ils), else the liaison
    /// phone of the ending's last letter when a form rule fired but base already ends in that phone (restent-elles),
    /// else the first phone of the clitic. The vowel is read as in kept_vowel, from the host without its ending, the
    /// ending's last letter if a liaison phone follows, and the letters of the clitic. Known limit: -tu is not in the
    /// clitic list of the French model, so parles-tu is read paʁlty, not paʁləty with the e that the rule of three consonants keeps.
    fn kept_before_ending(
        &self,
        key: &str,
        base: &Packed,
        host: &Packed,
        form: bool,
        clitic_key: &str,
        clitic: &Packed,
    ) -> Option<Packed> {
        let spelling = &self.crf.spelling;
        let letters: Vec<char> = key.to_lowercase().chars().collect();
        let j = letters.iter().rposition(|c| spelling.vowel_letters.contains(c))?;
        if j + 1 == letters.len() || !letters.iter().all(|c| self.crf.index.contains_key(c)) {
            return None;
        }
        let solid: Vec<&str> = base.phones().into_iter().filter(|p| *p != STRESS).collect();
        if solid.len() < 2 || solid[solid.len() - 2..].iter().any(|p| spelling.vowel(p)) {
            return None;
        }
        if self.crf.best_labels(&letters).labels[j..].iter().any(|y| !y.is_empty()) {
            return None;
        }
        let (own, formed) = (base.phones(), host.phones());
        let last = letters[letters.len() - 1];
        // The phones after the inserted vowel inside the host: the liaison the form added, or the liaison phone of the
        // last letter that base already ends in.
        let liaison: Vec<String> = if formed.len() > own.len() && formed.starts_with(&own) {
            formed[own.len()..].iter().map(|p| p.to_string()).collect()
        } else if formed != own {
            return None;
        } else if let Some(p) = self.context.liaison.get(&last).filter(|q| {
            form && Context::edge(clitic, false).is_some_and(|p| spelling.vowel(p))
                && Context::edge(base, true) == Some(q.as_str())
        }) {
            vec![p.clone()]
        } else {
            vec![]
        };
        let next = liaison.first().map(|p| p.as_str()).or(Context::edge(clitic, false))?;
        if spelling.vowel(next) {
            return None;
        }
        let word: Vec<char> = letters[..=j]
            .iter()
            .copied()
            .chain((!liaison.is_empty()).then_some(last))
            .chain(clitic_key.to_lowercase().chars().filter(|&c| c != '-'))
            .collect();
        if !word.iter().all(|c| self.crf.index.contains_key(c)) {
            return None;
        }
        let label = self.crf.best_labels(&word).labels[j];
        if !label.iter().any(|p| spelling.vowel(p)) {
            return None;
        }
        let phones: Vec<String> =
            own.iter().map(|p| p.to_string()).chain(label.iter().map(|p| p.to_string())).chain(liaison).collect();
        Some(Packed::new(&phones))
    }

    /// The phones between a host and its enclitic, both as read: none, unless the host ends in a vowel letter and its
    /// reading in two consonant phones and the clitic starts with a consonant phone. Then that vowel letter is read as
    /// the model reads it inside the host and the letters of the clitic, if that has a vowel phone (French
    /// semble-t-il sɑ̃blətil, montre-le, where the ə stays after two consonants, but aime-t-il ɛmtil).
    fn kept_vowel(&self, key: &str, host: &Packed, clitic_key: &str, clitic: &Packed) -> Packed {
        let spelling = &self.crf.spelling;
        let solid: Vec<&str> = host.phones().into_iter().filter(|p| *p != STRESS).collect();
        let host_key = key.to_lowercase();
        let consonants = solid.len() >= 2 && solid[solid.len() - 2..].iter().all(|p| !spelling.vowel(p));
        let before = Context::edge(clitic, false).is_some_and(|p| !spelling.vowel(p));
        if !consonants || !before || !host_key.chars().next_back().is_some_and(|c| spelling.vowel_letters.contains(&c))
        {
            return Packed::new(&[]);
        }
        let word: Vec<char> = host_key.chars().chain(clitic_key.to_lowercase().chars().filter(|&c| c != '-')).collect();
        if !word.iter().all(|c| self.crf.index.contains_key(c)) {
            return Packed::new(&[]);
        }
        let label = self.crf.best_labels(&word).labels[host_key.chars().count() - 1];
        if !label.iter().any(|p| spelling.vowel(p)) {
            return Packed::new(&[]);
        }
        Packed::new(&label.iter().map(|p| p.to_string()).collect::<Vec<_>>())
    }

    /// Join the readings of the parts of one word. One ˈ is kept: that of the first stressed part where the compound
    /// section sets stress_first, else that of the last.
    fn join(&self, parts: &[Packed]) -> Packed {
        self.join_with(parts, self.compounds.as_ref().is_some_and(|c| c.stress_first))
    }

    /// join, with first in place of stress_first.
    fn join_with(&self, parts: &[Packed], first: bool) -> Packed {
        let stressed: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].phones().contains(&STRESS)).collect();
        self.join_at(parts, if first { stressed.first() } else { stressed.last() }.copied())
    }

    /// Join the readings of the parts of one word and keep only the ˈ of part keep.
    fn join_at(&self, parts: &[Packed], keep: Option<usize>) -> Packed {
        Packed::new(
            &parts
                .iter()
                .enumerate()
                .flat_map(|(i, r)| {
                    r.phones().into_iter().filter(move |p| *p != STRESS || Some(i) == keep).map(String::from)
                })
                .collect::<Vec<_>>(),
        )
    }

    /// Spell an abbreviation of at least min capitals by the names of its letters (SPD ɛspeːˈdeː, ARD aːɛʁˈdeː), or
    /// None. Only the last name keeps its ˈ, and only where the language has lexical stress.
    pub(crate) fn spell(&self, w: &str, min: usize) -> Option<Packed> {
        if !w.chars().all(char::is_uppercase) {
            return None;
        }
        let letters: Vec<char> = w.chars().flat_map(char::to_lowercase).collect();
        let spelling = &self.crf.spelling;
        // A frequent word of 3 or 4 letters is never spelled (SEHR, JUST).
        if letters.len() < min || self.short_words.contains(&letters.iter().collect::<String>()) {
            return None;
        }
        // A word with a vowel letter is spelled only if it does not look like a word and has at most 4 letters, or at
        // most 6 and starts with three or more consonants that are no known onset (DSGVO, NSDAP, but NVIDIA, SHRIMPS).
        if letters.iter().any(|c| spelling.vowel_letters.contains(c)) {
            let runs: Vec<&[char]> = letters
                .chunk_by(|a, b| spelling.vowel_letters.contains(a) == spelling.vowel_letters.contains(b))
                .collect();
            let onset = |r: &[char]| spelling.onset_letters.contains(&r.iter().collect::<String>());
            // It looks like a word if it has 3 or more letters and its consonant runs are a known onset first, one
            // letter or two ending in an onset inside, and one letter last (NATO, PSOE).
            let word_like = letters.len() >= 3
                && runs.iter().enumerate().filter(|(_, r)| !spelling.vowel_letters.contains(&r[0])).all(
                    |(i, r)| match i {
                        0 => onset(r),
                        _ if i == runs.len() - 1 => r.len() == 1,
                        _ => r.len() == 1 || r.len() == 2 && onset(&r[1..]),
                    },
                );
            let unpronounceable = letters.len() <= 6
                && !spelling.vowel_letters.contains(&letters[0])
                && runs[0].len() >= 3
                && !onset(runs[0]);
            if letters.len() > 4 && !unpronounceable || word_like {
                return None;
            }
        }
        // None if a letter has no name.
        let names: Vec<&Vec<String>> = letters.iter().map(|c| self.letter_names.get(c)).collect::<Option<_>>()?;
        let last = names.len() - 1;
        let mark = self.crf.spelling.stress == Stress::Lexical;
        let (mut out, mut open) = (vec![], false);
        for (i, x) in names.iter().enumerate() {
            let mut ph: Vec<String> = x.iter().filter(|p| *p != STRESS || mark && i == last).cloned().collect();
            if self.spell_close_unstressed && i != last {
                for p in &mut ph {
                    *p = match p.as_str() {
                        "ɛ" => "e".into(),
                        "ɔ" => "o".into(),
                        _ => std::mem::take(p),
                    };
                }
            }
            if open && let Some(c) = ph.iter().find(|p| *p != STRESS).filter(|p| !spelling.vowel(p)) {
                let d = match c.as_str() {
                    "tʃ" | "ts" => "t",
                    "dʒ" | "dz" => "d",
                    c => c,
                };
                ph.insert(0, d.to_string());
            }
            open = self.spell_double_after_stress
                && x.last().is_some_and(|p| spelling.vowel(p))
                && x.iter()
                    .rposition(|p| p == STRESS)
                    .is_some_and(|s| x[s..].iter().filter(|p| spelling.vowel(p)).count() == 1);
            out.extend(ph);
        }
        Some(Packed::new(&out))
    }

    /// Read a lower-cased word with the CRF, and with the segmenter if its log probability is below ln gate. A word
    /// with a letter outside the alphabet reads empty.
    pub fn crf_read(&self, w: &[char]) -> Vec<String> {
        if w.is_empty() || !w.iter().all(|c| self.crf.index.contains_key(c)) {
            return vec![];
        }
        // Only the segmenter gate reads the log probability, so without a segmenter the forward pass is left out.
        if self.compounds.is_none() {
            return self.crf_pick(w, &self.crf.best_labels(w), |piece| self.crf.best_labels(piece));
        }
        self.crf_pick(w, &self.crf.best(w), |piece| self.crf.best(piece))
    }

    /// The reading of crf_read for w, a word of the alphabet, given r, the best reading of w, and best, which gives the
    /// best reading of a piece (dist.rs gives them from its own CRF results).
    pub fn crf_pick<'a>(&'a self, w: &[char], r: &Reading<'a>, best: impl Fn(&[char]) -> Reading<'a>) -> Vec<String> {
        let spelling = &self.crf.spelling;
        let mark = spelling.stress == Stress::Lexical;
        if let Some(c) = self.compounds.as_ref().filter(|c| r.log_prob < c.log_gate)
            && let Some(parts) = c.split(w, &self.crf.spelling.vowel_letters)
        {
            let (mut labels, mut stressed, mut log_prob) = (vec![], vec![], c.log_gate);
            for (h, part) in parts.iter().enumerate() {
                if h > 0 {
                    // The hyphen between two hyphen parts is not in any part. It gets the empty label, so labels
                    // keep one entry per letter of w and stress indices stay aligned with w.
                    labels.push(&[][..]);
                }
                for piece in part {
                    let p = best(piece);
                    log_prob += p.log_prob;
                    stressed.extend(p.stress.map(|q| labels.len() + q));
                    labels.extend(p.labels);
                }
            }
            // A split inside a hyphen part is kept only if ln gate plus the summed log probabilities of the parts is
            // above that of the whole reading. The stress goes to the first or last stressed part (stress_first).
            if log_prob > r.log_prob || parts.iter().all(|x| x.len() == 1) {
                let q = if c.stress_first { stressed.first() } else { stressed.last() };
                return add_stress_mark(
                    &labels,
                    w,
                    q.copied().filter(|_| mark),
                    &self.stress_onsets,
                    &spelling.vowel_phones,
                );
            }
        }
        add_stress_mark(&r.labels, w, r.stress.filter(|_| mark), &self.stress_onsets, &spelling.vowel_phones)
    }
}
