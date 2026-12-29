//! Stage 2, shape: what kind of piece a key is. The first rule of Language::rules that applies gives the reading or a
//! new key (Step). A key that no rule takes goes to the guesser (Language::guessed).

use crate::dist::Mode;
use crate::model::classes::{ACCENT, APOSTROPHE, HYPHEN, UNIT, UNIT_JOIN};
use crate::model::{HyphenStress, Language, LetterName, respelled};
use crate::packed::Packed;
use crate::stages::context::Bound;
use crate::stages::lookup::first_case;
use crate::stages::scan::{Key, single_capital};
use std::cell::OnceCell;

/// How often the stress of a hyphen word with two or more stressed parts is right (hyphen_parts).
const STRESS_RIGHT: f64 = 0.83;

/// What a rule of shape gives for a key.
enum Step<R> {
    /// The reading.
    Done(R),
    /// A key to read in place of this one: without a mark, without dots, collapsed, cut at a run of capitals.
    Again(String),
}

/// What a word in capitals on a line in capitals reads as (Language::caps_text).
pub(crate) enum Caps<'a> {
    /// Nothing: a Roman numeral or a range of them.
    Empty,
    /// The exception entry of this key.
    Entry(&'a String),
    /// This text, read with reading.
    Text(String),
}

/// A rule of shape: its step for a piece, None if it does not apply.
type Rule<M> = fn(&Language, &M, &Piece<'_>) -> Option<Step<<M as Mode>::R>>;

/// The word of a key without its marks, and what the rules read off it (Language::word_of).
struct Word {
    /// The word up to its first dot, without a leading dot, in the model's form (Language::straight).
    written: String,
    /// The letters of written.
    n: usize,
    /// Whether the word is a piece of a dotted chain (z.B., U.S.): a dot is before it, or a dot and more text follow
    /// it.
    chained: bool,
    /// Whether a dot follows the word.
    dotted: bool,
    /// Whether text follows that dot.
    after_dot: bool,
    /// written transliterated (Language::transliterate), and that in lower case.
    normal: String,
    lower: String,
    /// Whether lower has a vowel letter.
    vowel: bool,
    /// Whether every letter of written is a capital.
    capitals: bool,
}

/// A key that shape reads, in its parts. Its chain form and its word are made on first use.
struct Piece<'a> {
    key: Key<'a>,
    chain: OnceCell<String>,
    word: OnceCell<Word>,
}

impl Piece<'_> {
    /// The key without CAPS and whitespace, as the keys of chains are written (z. B. as z.B., J.‐C. as J.-C.).
    fn chain(&self, lang: &Language) -> &str {
        self.chain.get_or_init(|| lang.straight(self.key.text).chars().filter(|c| !c.is_whitespace()).collect())
    }

    fn word(&self, lang: &Language) -> &Word {
        self.word.get_or_init(|| lang.word_of(&self.key))
    }
}

impl Language {
    /// Read one word in mode m (dist.rs): by the first rule that applies, else by the guesser.
    pub(crate) fn reading<M: Mode>(&self, m: &M, raw: &str) -> M::R {
        let p = Piece { key: Key::new(raw, &self.classes), chain: OnceCell::new(), word: OnceCell::new() };
        for rule in Self::rules::<M>() {
            match rule(self, m, &p) {
                Some(Step::Done(r)) => return r,
                Some(Step::Again(s)) => return self.reading(m, &s),
                None => {}
            }
        }
        self.guessed(m, &p)
    }

    /// The rules of shape, in the order they are tried. The first six look at the key with its marks, the others at its
    /// word.
    fn rules<M: Mode>() -> [Rule<M>; 23] {
        [
            Self::inner_mark,
            Self::chain_row,
            Self::capital_chain,
            Self::capitals_line,
            Self::unit_symbol,
            Self::edge_mark,
            Self::chain_letter,
            Self::dotted_row,
            Self::initial,
            Self::two_capitals,
            Self::row,
            Self::dotless_row,
            Self::roman_numeral,
            Self::stretched,
            Self::with_ending,
            Self::consonant_capitals,
            Self::unheld_piece,
            Self::letter,
            Self::abbreviation,
            Self::capitals_row,
            Self::with_clitic,
            Self::capital_run,
            Self::hyphen_parts,
        ]
    }

    /// The word of key k. Earlier rules take every key with CAPS or a lead other than a dot.
    fn word_of(&self, k: &Key) -> Word {
        let written = self.straight(k.word);
        let n = written.chars().count();
        let normal = self.transliterate(&written);
        let lower = normal.to_lowercase();
        let after_dot = k.dotted.len() > 1;
        Word {
            chained: (k.lead == "." || after_dot) && n <= 2,
            dotted: !k.dotted.is_empty(),
            after_dot,
            vowel: self.crf.spelling.vowel_letter_in(lower.chars()),
            capitals: written.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase),
            written,
            n,
            normal,
            lower,
        }
    }

    /// A word with one mark of joined_marks inside: the readings of the letters before and after the mark, but the last
    /// phone before it and the first after it as in the word without the mark (것 kʌt, ‘것’이라고 kʌs’ilako). The mark is a
    /// phone of the reading. read leaves it out (text/mod.rs).
    fn inner_mark<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let (before, mark, after) = self.at_mark(p.key.text)?;
        if self.at_mark(after).is_some() {
            return None;
        }
        let whole = self.word(&format!("{before}{after}"));
        let whole: Vec<&str> = whole.phones().collect();
        let joined = |x: &[Packed]| {
            let [a, b] = [&x[0], &x[1]].map(|r| r.phones().collect::<Vec<_>>());
            // whole[i..k]: from the last phone of a to the first of b, if the phones beside them are the same.
            let (i, rest) = (a.len().checked_sub(1)?, b.get(1..)?);
            let k = whole.len().saturating_sub(rest.len());
            let same = i < k && whole[..i].last() == a[..i].last() && whole.get(k) == rest.first();
            let (left, right) = if same { whole[i..k].split_at(k - i - 1) } else { (&a[i..], &b[..1]) };
            Some(Packed::new(a[..i].iter().chain(left).chain([&mark]).chain(right).chain(rest)))
        };
        m.push(&[self.reading(m, before), self.reading(m, after)], joined).map(Step::Done)
    }

    /// A chain by its entry (z.B., e.g., E.g., on a line in capitals in any case, scan.rs chains).
    fn chain_row<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        Some(Step::Done(m.sure(self.chain_entry(p.chain(self), p.key.caps)?.clone())))
    }

    /// A merged chain of single capitals that the list does not hold is spelled (F.B.I.), else read as a word
    /// (N.A.S.A.).
    fn capital_chain<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let pieces: Vec<&str> = p.chain(self).strip_suffix('.')?.split('.').collect();
        if pieces.len() < 2 || !pieces.iter().all(|p| single_capital(p.chars())) {
            return None;
        }
        let letters = pieces.concat();
        Some(match self.spell(&letters, 2) {
            Some(x) => Step::Done(m.sure(x)),
            None => Step::Again(letters),
        })
    }

    /// A word in capitals on a line in capitals (scan.rs mark_capitals), read by caps_text.
    fn capitals_line<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        p.key.caps.then(|| {
            Step::Done(match self.caps_text(p.key.text) {
                Caps::Empty => m.sure(Packed::empty()),
                Caps::Entry(k) => m.sure(self.exceptions[k].clone()),
                Caps::Text(t) => self.reading(m, &t),
            })
        })
    }

    /// A unit symbol, its key after whitespace or a mark of the role unit or unit_join (°C, km/h).
    fn unit_symbol<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let k = &p.key;
        let c = k.lead.chars().next().filter(|c| c.is_whitespace() || self.classes.is(*c, UNIT | UNIT_JOIN))?;
        let w = &k.text[k.lead.len()..];
        let bare = w.strip_suffix('.').unwrap_or(w);
        let written = self.straight(bare);
        // One letter with an apostrophe or hyphen after it (20 m-) reads by word if held or with a capital.
        if written.chars().count() > 1 {
            let symbol =
                self.entry(&written).is_none() && !bare.chars().any(char::is_uppercase) && !self.has_vowel_letter(bare);
            return Some(if symbol { Step::Done(m.sure(Packed::empty())) } else { Step::Again(w.to_string()) });
        }
        // One letter reads its entry, after whitespace first with its dot (1990 p. 45), else empty.
        let dotted = c.is_whitespace().then(|| self.straight(w)).and_then(|k| self.exceptions.get(&k));
        Some(Step::Done(m.sure(dotted.or_else(|| self.entry(&written)).cloned().unwrap_or_else(Packed::empty))))
    }

    /// An apostrophe or hyphen at an edge of the key ('em, F- of F-16): edged.
    fn edge_mark<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let edge = |c: &char| self.classes.is(*c, APOSTROPHE | ACCENT | HYPHEN);
        let (lead, trail) = (p.key.lead.chars().next().filter(edge), p.key.text.chars().next_back().filter(edge));
        (lead.is_some() || trail.is_some()).then(|| Step::Done(self.edged(m, &p.key, lead, trail)))
    }

    /// One letter of a dotted chain (z.B., U.S.) reads empty.
    fn chain_letter<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        (w.chained && w.n < 2).then(|| Step::Done(m.sure(Packed::empty())))
    }

    /// The exception list with a trailing dot (usw.), also with the case of its first letter swapped (sr. as Sr.).
    fn dotted_row<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        if !w.dotted || w.after_dot {
            return None;
        }
        Some(Step::Done(m.sure(self.dotted_entry(&format!("{}.", w.written))?.clone())))
    }

    /// A single capital before a dot by its letter name (Robert A. Heinlein), not by the entry of its lower case.
    fn initial<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        if !w.dotted || !single_capital(w.written.chars()) {
            return None;
        }
        Some(Step::Done(m.sure(self.spell(&w.written, 1)?)))
    }

    /// Two capitals held only as an unstressed lower-case word are spelled (spelled_caps: AI).
    fn two_capitals<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        if !self.spelled_caps(&w.written) {
            return None;
        }
        Some(Step::Done(m.sure(self.spell(&w.written, 2)?)))
    }

    /// The exception list as written, lower-cased and transliterated.
    fn row<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        let x = self.entry(&w.written).or_else(|| self.entry(&w.normal))?;
        Some(Step::Done(m.sure(x.clone())))
    }

    /// The dotted entry of a word written without its dots (zB, bzw), without a vowel letter also in the other case (sr
    /// as Sr.).
    fn dotless_row<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        if w.dotted {
            return None;
        }
        let written = &w.written;
        let k = self.dotless.get(written).or_else(|| {
            let lower = !w.vowel && written.starts_with(char::is_lowercase);
            let swapped = lower.then(|| self.swapped(&format!("{written}."))).flatten()?;
            self.dotless.get(swapped.strip_suffix('.').unwrap_or(&swapped))
        })?;
        Some(Step::Done(m.sure(self.exceptions[k].clone())))
    }

    /// A Roman numeral or a range of them reads empty (numeral).
    fn roman_numeral<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        self.numeral(&p.word(self).written).then(|| Step::Done(m.sure(Packed::empty())))
    }

    /// One letter three times is spelled (www, XXX). More often it reads as its letter once (kkkkk). A letter whose
    /// capital is two letters (ß), and any other stretched word (sooo), is left to collapse.
    fn stretched<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = &p.word(self).written;
        let mut cs = w.chars().flat_map(char::to_lowercase);
        if let Some(c) = cs.next()
            && w.chars().nth(2).is_some()
            && cs.all(|x| x == c)
            && w.chars().all(|x| x.to_uppercase().nth(1).is_none())
        {
            if w.chars().nth(3).is_some() {
                return w.chars().next().map(|c| Step::Again(c.to_string()));
            }
            if let Some(x) = self.spell(&w.to_uppercase(), 2) {
                return Some(Step::Done(m.sure(x)));
            }
        }
        self.collapse(w).map(Step::Again)
    }

    /// A host and its ending (ending: UK's, LLMs), outside a dotted chain.
    fn with_ending<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        if w.chained {
            return None;
        }
        self.ending(m, &w.written).map(Step::Done)
    }

    /// A word without a vowel letter that starts and ends with a capital is spelled, also in mixed case (KfW).
    fn consonant_capitals<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        let capital = |c: Option<char>| c.is_some_and(char::is_uppercase);
        if w.chained || w.vowel || !capital(w.written.chars().next()) || !capital(w.written.chars().next_back()) {
            return None;
        }
        Some(Step::Done(m.sure(self.spell(&w.written.to_uppercase(), 2)?)))
    }

    /// A piece of a dotted chain, or one small consonant before a dot (p., g... gut), that no list holds reads empty.
    fn unheld_piece<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        let lone = w.dotted && w.n == 1 && !w.vowel && !w.capitals;
        (w.chained || lone).then(|| Step::Done(m.sure(Packed::empty())))
    }

    /// One letter by its name.
    fn letter<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let w = p.word(self);
        if w.n != 1 {
            return None;
        }
        let upper = w.written.to_uppercase();
        Some(Step::Done(m.sure(self.spell(&upper, 1).filter(|_| upper.chars().count() == 1)?)))
    }

    /// An abbreviation by the names of its letters (spell: SPD).
    fn abbreviation<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        Some(Step::Done(m.sure(self.spell(&p.word(self).written, 2)?)))
    }

    /// A word in capitals that is no abbreviation by its entry with a capital (JINPING as Jinping).
    fn capitals_row<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let title = first_case(&Some(p.word(self)).filter(|w| w.capitals)?.lower, true)?;
        Some(Step::Done(m.sure(self.exceptions.get(&title)?.clone())))
    }

    /// A word with a clitic (clitic: qu'un, va-t-il, diz-se).
    fn with_clitic<M: Mode>(&self, m: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        self.clitic(m, &p.word(self).normal).map(Step::Done)
    }

    /// A run of capitals after a lower-case letter, at the end or before a hyphen or an ending, is split off as a
    /// hyphen part (MotoGP, BundID-Konto, but BioNTech).
    fn capital_run<M: Mode>(&self, _: &M, p: &Piece<'_>) -> Option<Step<M::R>> {
        let letters: Vec<char> = p.word(self).written.chars().collect();
        let run_end = |i: usize| letters[i..].iter().position(|c| !c.is_uppercase()).map_or(letters.len(), |k| i + k);
        let vowel_before = |i: usize| self.crf.spelling.vowel_letter_in(letters[..i].iter().copied());
        let rest = |i: usize| &letters[run_end(i)..];
        // The letters are straightened already (Word::written), and an ending key is compared without a string.
        let ending = |r: &[char]| {
            r.first().is_none_or(|&c| c == '-') || self.endings.iter().any(|e| e.key.chars().eq(r.iter().copied()))
        };
        let run_at = |i: usize| {
            letters[i - 1].is_lowercase()
                && letters[i].is_uppercase()
                && letters[i + 1].is_uppercase()
                && ending(rest(i))
        };
        // A single lower-case consonant before such a run is spelled with it if spell accepts the two (mRNA, but sEXO).
        if letters.len() > 2 && !vowel_before(1) && run_at(1) {
            let run = letters[..run_end(1)].iter().collect::<String>().to_uppercase();
            if self.spell(&run, 2).is_some() {
                return Some(Step::Again(run + &rest(1).iter().collect::<String>()));
            }
        }
        let i = (2..letters.len().saturating_sub(1))
            .find(|&i| run_at(i) && letters[i - 2].is_alphabetic() && vowel_before(i))?;
        Some(Step::Again(letters[..i].iter().chain([&'-']).chain(&letters[i..]).collect()))
    }

    /// A hyphen word, each part read as a word of its own in the form it takes before the next (link). Words that the
    /// list or the known words hold together are one part (E-Mail of E-Mail-Adresse, dix-neuf of Covid-dix-neuf). The
    /// part of Hyphen::stress keeps its stress, or without one the next that has it. None, so that the word is read
    /// whole, without a hyphen section, or if a part has no reading or none has a stress.
    fn hyphen_parts<M: Mode>(&self, m: &M, piece: &Piece<'_>) -> Option<Step<M::R>> {
        let (hyphen, written) = (self.hyphen.as_ref()?, &piece.word(self).written);
        let words: Vec<&str> = written.split('-').collect();
        if words.len() < 2 || words.contains(&"") {
            return None;
        }
        // The filter holds a known hyphen word with a hyphen before it, and one to be read whole also as it is and with a
        // hyphen after it, as one word in 120 passes a single test by chance.
        let held = |a: &str, w: &str, b: &str| {
            let letters = self.letters(w);
            self.known.holds(&a.chars().chain(letters).chain(b.chars()).collect::<Vec<_>>())
        };
        let known = |w: &str| held("-", w, "") && held("", w, "") && held("", w, "-");
        // The parts: each time the most words that the exceptions or the known words hold together (Covid-|dix-neuf),
        // but not all of them, else one word.
        let (mut parts, mut rest) = (vec![], &words[..]);
        while !rest.is_empty() {
            let held = (2..=rest.len().min(words.len() - 1)).rev().find(|&k| {
                let run = rest[..k].join("-");
                self.entry(&run).is_some() || known(&run)
            });
            let (part, tail) = rest.split_at(held.unwrap_or(1));
            parts.push(part.join("-"));
            rest = tail;
        }
        // A spelled part is a lone capital or consonant, has two capitals or has no vowel letter.
        let lone = |p: &str| p.chars().nth(1).is_none();
        let spelled = |p: &str| {
            p.chars().filter(|c| c.is_uppercase()).count() > usize::from(!lone(p)) || !self.has_vowel_letter(p)
        };
        // A known word is read whole (Baden-Württemberg, vingt-deux).
        let any_spelled = parts.iter().any(|p| spelled(p));
        if !any_spelled && known(written) {
            return None;
        }
        // A lone letter or a spelled part reads by its entry as written or its names (A-Team, AT-and-T), the first part
        // by its entry with the hyphen, if there is one (anti-).
        let name = |p: &str| self.exceptions.get(p).cloned().or_else(|| self.spell(p, 1));
        let named = |p: &String| Some(p).filter(|p| lone(p) || spelled(p)).and_then(|p| name(p));
        let read = parts.iter().map(|p| named(p).map_or_else(|| self.reading(m, p), |x| m.sure(x)));
        let mut read: Vec<M::R> = read.collect();
        let prefix = self.entry(&format!("{}-", parts[0]));
        if let Some(x) = prefix {
            read[0] = m.sure(x.clone());
        }
        let marked = |r: &M::R| self.marks.marked(m.pick(r));
        let last = parts.len() - 1;
        let capital = |p: &String| p.starts_with(char::is_uppercase);
        let stressed = match hyphen.stress {
            HyphenStress::Last => last,
            // Both ends are lone letters (Q-and-A).
            _ if [0, last].iter().all(|&i| lone(&parts[i]) && spelled(&parts[i])) => last,
            // A phrase before a noun (Erste-Hilfe-Kurs, but siebenund-achzig-jährige), or two parts of one kind.
            HyphenStress::First if !any_spelled && last > 1 && parts[..last].iter().any(capital) => last - 1,
            HyphenStress::First if !any_spelled && hyphen.second_after.contains(&parts[0].to_lowercase()) => 1,
            HyphenStress::First => 0,
            HyphenStress::Whole if lone(&parts[0]) => 0,
            // The CRF does not know the names of letters. A phrase with an unstressed word inside stresses its last
            // part (over-the-counter).
            HyphenStress::Whole if any_spelled || !read[1..last].iter().all(marked) => last,
            HyphenStress::Whole => {
                let letters = self.letters(written);
                let at = self.crf.best_labels(&letters).stress.unwrap_or(0);
                let mut before = letters[..at].iter().filter(|&&c| c == '-').count();
                let hyphens = |p: &String| p.matches('-').count();
                parts
                    .iter()
                    .position(|p| before.checked_sub(hyphens(p) + 1).map(|n| before = n).is_none())
                    .unwrap_or(last)
            }
        };
        // The list holds the first part without a stress, but the word stresses it: the CRF reads it (Ist-Zustand), but
        // not an entry with the hyphen (mid-).
        if stressed == 0 && prefix.is_none() && !lone(&parts[0]) && !marked(&read[0]) {
            read[0] = m.crf(self, &self.letters(&parts[0]));
        }
        let keep = (stressed..=last).chain((0..stressed).rev()).find(|&i| marked(&read[i]));
        if keep.is_none() && self.marks.0.is_some() || read.iter().any(|r| m.pick(r).is_empty()) {
            return None;
        }
        let joined = m.push(&read, |x| {
            let mut x = x.to_vec();
            // A spelled part takes no form and gives none.
            for i in (1..x.len()).filter(|&i| !spelled(&parts[i - 1]) && !spelled(&parts[i])) {
                (x[i - 1], x[i]) = self.link(&parts[i - 1], &x[i - 1], &format!("-{}", parts[i]), &x[i], Bound::Space);
            }
            Some(self.join_at(&x, keep))
        })?;
        // The choice between two stressed parts is a guess, but not where the last one always has the stress.
        let guess = hyphen.stress != HyphenStress::Last && read.iter().filter(|r| marked(r)).count() > 1;
        let right = if guess { STRESS_RIGHT } else { 1.0 };
        Some(Step::Done(m.guessed(joined, right, || held("-", written, ""))))
    }

    /// The letters that the CRF and the segmenter read for w: in lower case, respelled by the rules of the model in
    /// file order (model/mod.rs Respell), in the alphabet.
    fn letters(&self, w: &str) -> Vec<char> {
        self.transliterate(&respelled(&self.respell, w.to_lowercase())).chars().collect()
    }

    /// The guesser: the CRF and the segmenter read the word (letters). A rule looks at its reading first.
    fn guessed<M: Mode>(&self, m: &M, p: &Piece<'_>) -> M::R {
        let w = p.word(self);
        let written = &w.written;
        let chars = self.letters(written);
        let voiced = || {
            !chars.is_empty()
                && self.crf.in_alphabet(&chars)
                && self
                    .crf
                    .best_labels(&chars)
                    .labels
                    .iter()
                    .any(|l| l.first().is_some_and(|p| self.crf.spelling.vowel(p)))
        };
        // Two or more letters without a vowel letter, not all capitals, and no letter read as a vowel: spelled in lower
        // case or with a capital first letter (Pd, ndr), else empty (kWh). With an h it reads empty too (hmm,
        // Hz).
        if w.n > 1 && !w.vowel && !w.capitals && !voiced() {
            let plain = written.chars().skip(1).all(char::is_lowercase) && !w.lower.contains('h');
            return m
                .sure(plain.then(|| self.spell(&written.to_uppercase(), 2)).flatten().unwrap_or_else(Packed::empty));
        }
        m.crf(self, &chars)
    }

    /// Whether w, two capitals, is spelled although the exception list holds it in lower case: the list holds only that,
    /// as an unstressed word (AI, IT), and w is no Roman numeral. scan.rs scan excepts it next to another word in
    /// capitals (CAPO DI LEUCA).
    pub(crate) fn spelled_caps(&self, w: &str) -> bool {
        let mut cs = w.chars();
        cs.next().is_some_and(char::is_uppercase)
            && cs.next().is_some_and(char::is_uppercase)
            && cs.next().is_none()
            && self.marks.0.is_some()
            && !self.exceptions.contains_key(w)
            && self.exceptions.get(&w.to_lowercase()).is_some_and(|x| !self.marks.marked(x))
            && !self.numeral(w)
    }

    /// Read a key k whose first or last character is an apostrophe or a hyphen. Without another character it reads
    /// empty.
    fn edged<M: Mode>(&self, m: &M, k: &Key, lead: Option<char>, trail: Option<char>) -> M::R {
        let raw = k.text;
        let (a, b) = (lead.map_or(0, char::len_utf8), raw.len() - trail.map_or(0, char::len_utf8));
        if a >= b {
            return m.sure(Packed::empty());
        }
        // The exception list with the word and the marks at its edges, as written and lower-cased ('em, 'n').
        let written = self.straight(&raw[if lead.is_some() { 0 } else { k.lead.len() }..k.lead.len() + k.word.len()]);
        let lower = written.to_lowercase();
        if let Some(x) = self.entry(&written) {
            return m.sure(x.clone());
        }
        if lead.is_none()
            && let Some(x) = self.typed_accent(raw)
        {
            return self.reading(m, &x);
        }
        let hyphen = |c: Option<char>| c.is_some_and(|c| self.classes.is(c, HYPHEN));
        // A word that ends in an apostrophe and is a clitic reads as that clitic (qu' before a quote mark).
        if trail.is_some()
            && !hyphen(trail)
            && let Some(c) = self.clitics.get(&lower)
        {
            return m.sure(c.clone());
        }
        // A single letter beside an apostrophe, or two lower-case letters without a vowel after one, is a clitic piece
        // or quoted. It reads by its entry (‘A), else a single capital or a letter between two by its name ('K', 'q'),
        // else by the model ('s, ´ll). A quoted abbreviation ('BP') takes the usual path.
        let inner = &raw[a..b];
        let key = self.straight(inner.split('.').next().unwrap_or(inner));
        let core: Vec<char> = self.transliterate(&key).to_lowercase().chars().collect();
        let clitic_piece = lead.is_some()
            && trail.is_none()
            && core.len() == 2
            && key.chars().all(char::is_lowercase)
            && !self.crf.spelling.vowel_letter_in(core.iter().copied());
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
            && let Some(x) = self.spell(&key, 1)
        {
            return m.sure(x);
        }
        self.reading(m, inner)
    }

    /// Whether the exception list or short_words holds w, a word in capitals, in lower case or as a name (DU, PARIS).
    pub(crate) fn listed(&self, w: &str) -> bool {
        let lower = self.straight(w).to_lowercase();
        let held = |k: &str| self.exceptions.contains_key(k) || self.short_words.contains(k);
        held(&lower) || first_case(&lower, true).is_some_and(|k| held(&k))
    }

    /// What w, a word in capitals on a line in capitals, reads as: an ordinary word in the case the exception list
    /// holds.
    pub(crate) fn caps_text(&self, w: &str) -> Caps<'_> {
        // In the form of the exception keys, with ' and - for every apostrophe and hyphen.
        let w = &self.straight(w);
        let bare = w.trim_matches(|c: char| !c.is_alphanumeric());
        let lower = bare.to_lowercase();
        let word = self.exceptions.contains_key(&lower) || self.short_words.contains(&lower);
        // A Roman numeral or a range of them reads empty, unless held as written (XL). With an ending (XIXE) the word
        // in lower case must not be held or frequent (VIE).
        let ordinal = !word
            && self
                .roman_endings
                .iter()
                .any(|e| bare.strip_suffix(&e.to_uppercase()).is_some_and(|b| self.roman(&format!("{b}{e}"))));
        let held = |k: &str| self.exceptions.contains_key(k);
        if self.numeral(bare) && !held(bare) || ordinal {
            return Caps::Empty;
        }
        let title = |s: &str| first_case(s, true).unwrap_or_else(|| s.to_string());
        // A word with a dot whose key the list holds in another case reads that entry (BZW. as bzw., MR. as Mr), unless
        // the word without its dot is held or frequent (NO. as no). An entry in lower case wins over that (USW., BS.).
        let dotted = w.ends_with('.');
        let entry = self.caps.get(&w.to_uppercase()).filter(|k| !word || **k == w.to_lowercase());
        if dotted && let Some(k) = entry {
            return Caps::Entry(k);
        }
        if dotted && !word && !bare.contains('-') && held(&title(&lower)) {
            return Caps::Text(format!("{}.", title(&lower)));
        }
        // A hyphen word whose leading parts the list holds as written, lower-cased, or with a capital on the first or
        // each part reads in that form (E-MAIL as E-Mail, KNOW-HOW as Know-how).
        let (key, dot) = w.split_at(w.find('.').unwrap_or(w.len()));
        if key.contains('-') {
            let lower = key.to_lowercase();
            let each = lower.split('-').map(title).collect::<Vec<_>>().join("-");
            let forms = [key.to_string(), lower.clone(), title(&lower), each];
            let n = key.split('-').count();
            let lead = |f: &String, k: usize| f.split('-').take(k).collect::<Vec<_>>().join("-");
            if let Some(f) = (2..=n)
                .rev()
                .find_map(|k| forms.iter().find(|f| held(&lead(f, k))).filter(|f| *f != key || !held(&lead(&lower, k))))
            {
                return Caps::Text(format!("{f}{dot}"));
            }
        }
        // form writes the first run of letters of a piece in the case the list holds: as written if only that is held
        // (USA), else in lower case (IT, US), with a capital first letter (Apple), or in mixed case (AFD as AfD), else
        // lower case.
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
                _ if !held(&lower) && self.caps.contains_key(key) => &self.caps[key],
                _ => &lower,
            });
            out.push_str(&p[end..]);
        };
        let mut out = String::with_capacity(w.len());
        for (i, part) in w.split('-').enumerate() {
            if i > 0 {
                out.push('-');
            }
            // A part without a vowel letter is spelled (SPD). Another one is cut at its apostrophes into pieces for
            // form.
            if !self.has_vowel_letter(part) {
                out.push_str(part);
                continue;
            }
            for (k, p) in part.split('\'').enumerate() {
                if k > 0 {
                    out.push('\'');
                }
                form(&mut out, p);
            }
        }
        Caps::Text(out)
    }

    /// w with each run of four or more equal letters, or three at its end in lower case, shortened to two letters if
    /// that form is held or frequent, else to one (sooo, AMEEEEN). None if w has no such run.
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

    /// Whether w is a Roman numeral or a hyphen range with one (I-III, IV-VI).
    fn numeral(&self, w: &str) -> bool {
        let letter = |p: &str| {
            let mut cs = p.chars();
            cs.next().is_some_and(|c| self.roman_numerals.contains(c)) && cs.next().is_none()
        };
        let part = |p: &str| self.roman(p) || letter(p);
        self.roman(w) || w.contains('-') && w.split('-').all(part) && w.split('-').any(|p| self.roman(p))
    }

    /// Whether w is a Roman numeral in standard form, in two or more letters (XIV, not V), or in one before an ending
    /// of roman_endings (Ier).
    fn roman(&self, w: &str) -> bool {
        let (base, suffix) = match self.roman_endings.iter().find(|e| w.len() > e.len() && w.ends_with(e.as_str())) {
            Some(e) => (&w[..w.len() - e.len()], true),
            None => (w, false),
        };
        (suffix || base.chars().count() > 1) && self.roman_value(base).is_some()
    }

    /// The value of the Roman numeral w of the letters of roman_numerals in standard form (IV, no IIII), None if it is
    /// none.
    pub(crate) fn roman_value(&self, w: &str) -> Option<u32> {
        const TENS: [&str; 9] = ["", "X", "XX", "XXX", "XL", "L", "LX", "LXX", "LXXX"];
        const ONES: [&str; 10] = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"];
        if w.is_empty() || !w.chars().all(|c| self.roman_numerals.contains(c)) {
            return None;
        }
        let at = |t: usize| Some(10 * t + ONES.iter().position(|x| w.strip_prefix(TENS[t]) == Some(x))?);
        (0..TENS.len()).find_map(at).map(|n| n as u32)
    }

    /// Spell an abbreviation of at least min capitals by the names of its letters (SPD ɛspeːˈdeː), or None.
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
        // A word with a vowel is spelled only if it is not word-like and has at most 4 letters, or at most 6 with three
        // or more consonants first that are no onset (DSGVO, but NVIDIA).
        if spelling.vowel_letter_in(letters.iter().copied()) {
            let runs: Vec<&[char]> = letters
                .chunk_by(|a, b| spelling.vowel_letters.contains(a) == spelling.vowel_letters.contains(b))
                .collect();
            let onset = |r: &[char]| spelling.onset_letters.contains(&r.iter().collect::<String>());
            // Word-like: 3 or more letters, a known onset first, one letter or two that end in an onset inside, and one
            // letter last (NATO).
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
        let names: Vec<&LetterName> = letters.iter().map(|c| self.letter_names.get(c)).collect::<Option<_>>()?;
        let last = names.len() - 1;
        Some(Packed::new(names.iter().enumerate().flat_map(|(i, &x)| x.form(i == last, i > 0 && names[i - 1].open))))
    }
}

#[cfg(all(test, feature = "models"))]
mod tests {
    /// With the letters I, V and X (fr-FR), roman takes the numerals 1 to 39 in two letters or more, or in one before
    /// an ending. With L as a fourth letter it takes 40 to 89 too, and with no letters none.
    #[test]
    fn roman_numerals_are_data() {
        let mut r = crate::G2P::load("fr-FR").unwrap();
        let lang = std::sync::Arc::get_mut(&mut r.lang).unwrap();
        assert_eq!(lang.roman_numerals, "IVX");
        let taken = ["II", "IV", "IX", "XIV", "XIX", "XXXIX", "Ve", "IVe", "Ier", "XIXème", "XXIe"];
        let not = ["I", "V", "X", "IIII", "VV", "IIV", "VX", "IXI", "XXXX", "XL", "L", "e", "ème", "XIXz"];
        let wrong: Vec<&str> =
            taken.into_iter().filter(|w| !lang.roman(w)).chain(not.into_iter().filter(|w| lang.roman(w))).collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(lang.numeral("II") && lang.numeral("I-III") && !lang.numeral("I-V"));
        lang.roman_numerals.push('L');
        assert!(lang.roman("XL") && lang.roman("LXXXIX"));
        assert!(!lang.roman("XXXX") && !lang.roman("LL") && !lang.roman("IL"));
        lang.roman_numerals.clear();
        assert!(taken.iter().all(|w| !lang.roman(w) && !lang.numeral(w)));
    }
}
