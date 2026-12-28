//! The drivers of read and ipa. scan finds the words, each distinct key is read once per cache, and Walk
//! (stages/context.rs) gives each word its reading in context. Big texts and many new words go to the thread pool.

pub(crate) mod cache;
mod pool;

use crate::dist::Dist;
use crate::model::Language;
use crate::model::classes::{Classes, GROUP, HYPHEN};
use crate::model::runs::{GAP, RunUnits};
use crate::packed::Packed;
use crate::stages::BEAM;
use crate::stages::context::{Bits, Walk, apart};
use crate::stages::heteronym::Text;
use crate::stages::scan::{LONG, NUMBER, Token, cut_at, is_letter, line_breaks, scan, space, zero_width};
pub(crate) use cache::Cache;
use cache::{Choices, Slot, trim};
use pool::{map, pool};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::sync::PoisonError;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_canonical};
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

/// A call that finds more than CAP words in the cache empties it first.
const CAP: usize = 500_000;
/// The least number of new words that are read on the thread pool.
const PAR: usize = 64;
/// The least text length in bytes that ipa cuts into pieces for the thread pool.
const BIG: usize = 1 << 20;

/// The cache entry of a reading of key w: with its set bits and whether it takes in the dot at the end of w.
fn slot(lang: &Language, w: &str, reading: Packed) -> Slot {
    let dot = !w.ends_with(is_letter) && !reading.is_empty() && lang.takes_dot(w);
    let heteronym = lang.heteronyms.as_ref().and_then(|h| h.find(w, &lang.classes));
    Slot { bits: lang.bits(w, &reading), reading, dot, heteronym }
}

/// A reading of a word in the sentence, with its set bits (Language::bits) and its probability.
type Read<'a> = (&'a Packed, (Bits, Bits), f64);

/// The readings of token t of s, the pick first, if it is a heteronym. nums are the written numbers of s.
fn heteronym<'a>(
    lang: &'a Language,
    s: &str,
    (t, e): (&Token, &Slot),
    nums: &[(usize, usize)],
) -> Option<Vec<(&'a Packed, f64)>> {
    let text = Text { s, nums, classes: &lang.classes };
    Some(lang.heteronyms.as_ref()?.choose(e.heteronym?, &text, (t.start, t.end)))
}

/// The end of a word that ends at byte end of s, past the dot after it if its reading takes that dot in (Dr. Müller).
/// The dot stays at the end of the text or a line (Er ist Dr.) and before a letter (St.Gallen). The dot of a written
/// number (9 a.m.) never ends a sentence.
fn past_dot(s: &str, end: usize, takes: bool, nums: &[(usize, usize)]) -> usize {
    if takes && !s[end..].starts_with('.') {
        return end + s[end..].chars().next().map_or(0, char::len_utf8);
    }
    if !takes || s[end + 1..].starts_with(is_letter) {
        return end;
    }
    if nums.get(nums.partition_point(|x| x.1 <= end)).is_some_and(|x| x.0 < end) {
        return end + 1;
    }
    let tail = s[end + 1..].trim_start_matches(space);
    if tail.chars().next().is_none_or(|c| line_breaks(c, false) > 0) { end } else { end + 1 }
}

/// Whether c starts a stretch that NFC changes apart from the text before it: combining class 0 and quick check yes.
/// The common scripts are tested by range first.
fn nfc_start(c: char) -> bool {
    matches!(
        c,
        '\0'..='\u{2ff}'
            | '\u{3041}'..='\u{3096}'
            | '\u{309b}'..='\u{30ff}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7a3}'
    ) || canonical_combining_class(c) == 0 && is_nfc_quick(std::iter::once(c)) == IsNormalized::Yes
}

/// The bytes (in nfc, in from) at which a stretch from and its NFC nfc split: no character of nfc has sources on both
/// sides. NFC is taken again here with the source of each character (UAX 15). If nfc is one character, or that does not
/// give nfc, there is none.
fn splits(from: &str, nfc: &str) -> Vec<(usize, usize)> {
    let mut pairs = vec![];
    if nfc.chars().nth(1).is_none() {
        return pairs;
    }
    let mut d: Vec<(char, usize)> = vec![];
    for (q, c) in from.char_indices() {
        decompose_canonical(c, |x| d.push((x, q)));
    }
    let ccc = |x: &(char, usize)| canonical_combining_class(x.0);
    d.split_mut(|x| ccc(x) == 0).for_each(|marks| marks.sort_by_key(ccc));
    // Each character of the NFC with the first and the last byte of from that it comes from.
    let mut out: Vec<(char, usize, usize)> = vec![];
    // The last starter in out, and the class of the last character after it (None: none after it).
    let (mut starter, mut last): (Option<usize>, Option<u8>) = (None, None);
    for (c, q) in d {
        let cc = canonical_combining_class(c);
        if let Some(k) = starter
            && last.is_none_or(|l| l < cc)
            && let Some(x) = compose(out[k].0, c)
        {
            out[k] = (x, out[k].1.min(q), out[k].2.max(q));
            continue;
        }
        (starter, last) = if cc == 0 { (Some(out.len()), None) } else { (starter, Some(cc)) };
        out.push((c, q, q));
    }
    if !out.iter().map(|x| x.0).eq(nfc.chars()) {
        return pairs;
    }
    // low[j]: the first byte of from that a character from j on comes from.
    let mut low = vec![from.len(); out.len() + 1];
    for j in (0..out.len()).rev() {
        low[j] = low[j + 1].min(out[j].1);
    }
    let (mut high, mut t) = (0, 0);
    for (j, &(c, _, hi)) in out.iter().enumerate() {
        if j > 0 && high < low[j] {
            pairs.push((t, low[j]));
        }
        (high, t) = (high.max(hi), t + c.len_utf8());
    }
    pairs
}

/// A text of the caller in NFC, the form that every later stage reads. at maps a byte of text back to the caller's s,
/// so spans and text left as written are the caller's. Where NFC moves a mark across the edge of a word, the mark is in
/// the word's span.
struct Composed<'a> {
    s: &'a str,
    text: Cow<'a, str>,
    /// The stretches that NFC changed, as short as they split, in order: start and end in text and in s.
    changed: Vec<[usize; 4]>,
    /// The written numbers, readings and spelled words, start and end in text, and whether it is no number.
    numbers: Vec<(usize, usize, bool)>,
}

impl<'a> Composed<'a> {
    /// A text in NFC, the common case, is borrowed after one pass over its characters.
    fn new(s: &'a str) -> Composed<'a> {
        if s.is_ascii() || s.chars().all(nfc_start) {
            return Composed { s, text: Cow::Borrowed(s), changed: vec![], numbers: vec![] };
        }
        let (mut text, mut changed, mut a) = (String::with_capacity(s.len()), vec![], 0);
        let starts = s.char_indices().filter(|x| x.0 > 0 && nfc_start(x.1)).map(|x| x.0);
        for b in starts.chain([s.len()]) {
            let (from, at) = (&s[a..b], text.len());
            text.extend(from.nfc());
            if text[at..] != *from {
                let (mut t, mut q) = (at, a);
                for (i, j) in splits(from, &text[at..]).into_iter().chain([(text.len() - at, b - a)]) {
                    changed.push([t, at + i, q, a + j]);
                    (t, q) = (at + i, a + j);
                }
            }
            a = b;
        }
        Composed { s, text: Cow::Owned(text), changed, numbers: vec![] }
    }

    /// The text with its Roman numerals and digit spans written out, then its bracketed readings, then its words of
    /// other letters and its signs. Each is a changed stretch, so a span inside it maps to all of it in s.
    fn numbered(self, lang: &Language) -> Composed<'a> {
        let run = |c: char| lang.runs.as_ref().is_some_and(|r| r.scan.is_letter(c));
        let first = |t: &str| lang.runs.as_ref().map_or(0, |r| r.first_unit(t));
        let letter = |c: char| {
            c.to_lowercase()
                .all(|l| lang.letter_names.contains_key(&l) || lang.spell.as_ref().is_some_and(|x| x.names(l)))
        };
        // The letters of a Roman numeral that no rule read (XIV2) stay as written.
        let named = |w: &str| match &lang.runs {
            Some(r) => w.chars().all(|c| letter(c) || r.foreign.iter().any(|x| x.holds(c.encode_utf8(&mut [0; 4])))),
            None if w.chars().nth(LONG).is_some() => false,
            None if w.chars().nth(1).is_none() => w.chars().all(letter),
            None => {
                let known = |c: char| letter(c) || !lang.transliterate(c.encode_utf8(&mut [0; 4])).is_empty();
                w.chars().all(known) && !lang.word(w).is_empty()
            }
        };
        let romans = lang.numbers.as_ref().and_then(|x| x.romans(&self.text, &|w| lang.roman_value(w)));
        let n = self.replaced(romans, false);
        let numbers = lang.numbers.as_ref().and_then(|x| x.rewrite(&n.text, &run, &first, &named));
        let n = n.replaced(numbers, false);
        let glosses = lang.runs.as_ref().and_then(|r| r.glosses(&n.text, |a, b| n.number(a, b).is_none()));
        let n = n.replaced(glosses, true);
        let gap = |c| lang.runs.as_ref().filter(|r| r.scan.classes.is(c, GROUP)).map_or("", |_| GAP);
        let spelled = lang.spell.as_ref().and_then(|x| x.rewrite(&n.text, |a, b| n.number(a, b).is_none(), gap));
        n.replaced(spelled, true)
    }

    /// self with its text replaced by a new text, self if there is none. Each of its spans [a, b, a2, b2] says that
    /// bytes a..b became a2..b2. It becomes a changed stretch and takes in those inside it (août in NFD).
    fn replaced(self, new: Option<(String, Vec<[usize; 4]>)>, gloss: bool) -> Composed<'a> {
        let Some((text, spans)) = new else { return self };
        // A byte of the old text outside the spans in text.
        let moved = |i: usize| match spans.partition_point(|y| y[1] <= i).checked_sub(1) {
            Some(k) => i + spans[k][3] - spans[k][1],
            None => i,
        };
        let (mut changed, mut k) = (vec![], 0);
        for x in self.changed.iter().map(Some).chain([None]) {
            while let Some(&[a, b, a2, b2]) = spans.get(k).filter(|y| x.is_none_or(|x| y[0] <= x[0])) {
                changed.push([a2, b2, self.at(a, false), self.at(b, true)]);
                k += 1;
            }
            if let Some(&[a, b, sa, sb]) = x {
                // A stretch inside a span (the û of 20 août in NFD) is part of the span's own stretch.
                if k > 0 && spans[k - 1][0] <= a && b <= spans[k - 1][1] {
                    continue;
                }
                changed.push([moved(a), moved(b), sa, sb]);
            }
        }
        let mut numbers: Vec<(usize, usize, bool)> =
            self.numbers.iter().map(|x| (moved(x.0), moved(x.1), x.2)).collect();
        numbers.extend(spans.iter().map(|y| (y[2], y[3], gloss)));
        numbers.sort_unstable();
        Composed { s: self.s, text: Cow::Owned(text), changed, numbers }
    }

    /// The written number that bytes a..b of text overlap, as its index in numbers.
    fn number(&self, a: usize, b: usize) -> Option<usize> {
        let k = self.numbers.partition_point(|x| x.1 <= a);
        self.numbers.get(k).filter(|x| x.0 < b).map(|_| k)
    }

    /// The ends of the written numbers in bytes lo..=hi of text, moved by -lo, for the context walk. A number joined by
    /// a hyphen to the letter before it is part of a name (F-16) and left out.
    fn ends(&self, lang: &Language, lo: usize, hi: usize) -> Vec<usize> {
        let hyphen = |c: char| lang.classes.is(c, HYPHEN);
        let named = |a: usize| self.text[..a].strip_suffix(hyphen).is_some_and(|h| h.ends_with(char::is_alphabetic));
        let ends = self.numbers.iter().filter(|x| x.1 > lo && x.1 <= hi && !x.2 && !named(x.0));
        ends.map(|x| x.1 - lo).collect()
    }

    /// The written numbers that bytes lo..hi of text overlap, moved by -lo and cut to that piece.
    fn marks(&self, lo: usize, hi: usize) -> Vec<(usize, usize)> {
        let inside = self.numbers.iter().filter(|x| x.0 < hi && x.1 > lo && !x.2);
        inside.map(|x| (x.0.max(lo) - lo, x.1.min(hi) - lo)).collect()
    }

    /// The byte of s at byte i of text. Inside a changed stretch it is its start, or its end for an end (up).
    fn at(&self, i: usize, up: bool) -> usize {
        let k = self.changed.partition_point(|x| x[0] <= i);
        let Some(&[a, b, sa, sb]) = k.checked_sub(1).map(|k| &self.changed[k]) else { return i };
        if i >= b {
            return sb + (i - b);
        }
        if i == a {
            return sa;
        }
        if up { sb } else { sa }
    }

    /// The words of read with their spans moved to s. The words that overlap a written number become one word, with the
    /// counter that touches it. Its phones are theirs with the gap between them, its probability is 1.
    fn spans(&self, lang: &Language, words: Vec<Word>) -> Vec<Word> {
        let (mut out, mut last): (Vec<Word>, usize) = (vec![], 0);
        // The written number of the last word of out and its end in text.
        let (mut num, mut end): (Option<usize>, usize) = (None, 0);
        // The readings after that of the last word of out that join it, put together once.
        let mut parts: Vec<Packed> = vec![];
        let join = |out: &mut Vec<Word>, parts: &mut Vec<Packed>| {
            if let Some(w) = out.last_mut().filter(|_| !parts.is_empty()) {
                let rest = parts.iter().flat_map(|x| std::iter::once(GAP).chain(x.phones()));
                w.reading.packed = Packed::new(w.reading.packed.phones().chain(rest));
                parts.clear();
            }
        };
        for mut w in words {
            let k = self.number(w.start, w.end);
            // A word that the number pass wrote whole is certain. One with letters of the caller keeps its probability.
            if k.is_some_and(|i| self.numbers[i].0 <= w.start && w.end <= self.numbers[i].1 && !self.numbers[i].2) {
                w.reading.p = 1.0;
            }
            // The last written number the word overlaps, since a word may run over several (1조3308억27000만).
            let k_last = k.map(|i| i + self.numbers[i + 1..].iter().take_while(|x| x.0 < w.end).count());
            let counter = num.is_some_and(|i| self.numbers[i].1 == end && end == w.start && !self.numbers[i].2)
                && lang
                    .numbers
                    .as_ref()
                    .is_some_and(|x| x.cues.counters.iter().any(|c| *c == self.text[w.start..w.end]));
            if let Some(prev) = out.last_mut().filter(|_| num.is_some() && (k == num || k.is_none() && counter)) {
                parts.push(w.reading.packed);
                prev.reading.p *= w.reading.p;
                (num, end, last) = (k_last.or(num), w.end.max(end), self.at(w.end, true).max(last));
                prev.end = last;
                continue;
            }
            let start = self.at(w.start, false).max(last);
            (num, end, last) = (k_last, w.end, self.at(w.end, true).max(start));
            let alternatives = if k.is_some() { vec![] } else { w.alternatives };
            join(&mut out, &mut parts);
            out.push(Word { start, end: last, reading: w.reading, alternatives });
        }
        join(&mut out, &mut parts);
        out
    }

    /// The caller's text at bytes a..b of text, a gap between two spans. Inside a written number it is the text itself.
    fn orig(&self, a: usize, b: usize) -> &str {
        if a < b && self.number(a, b).is_some_and(|k| self.numbers[k].0 <= a && b <= self.numbers[k].1) {
            return &self.text[a..b];
        }
        let x = self.at(a, true);
        &self.s[x..self.at(b, false).max(x)]
    }
}

/// One reading of a word in context with its probability.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    packed: Packed,
    /// How likely the reading is right, 1 when nothing was guessed.
    pub p: f64,
}

impl Reading {
    /// The reading as one IPA string.
    pub fn ipa(&self) -> &str {
        self.packed.ipa()
    }

    /// The reading, one item per sound. ˈ is an item of its own.
    pub fn phones(&self) -> Vec<&str> {
        self.packed.phones().collect()
    }
}

/// One word of a text read by Reader::read.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Word {
    /// The first byte of the word in the text.
    pub start: usize,
    /// The byte after the word, after its dot if ipa drops that dot (an abbreviation inside a sentence, Dr. Müller).
    pub end: usize,
    /// The reading ipa gives.
    pub reading: Reading,
    /// The other readings, most probable first. One may have a higher p than reading.
    pub alternatives: Vec<Reading>,
}

/// Read the words of s with at most k readings each (Reader::read). A word without a reading is left out. The context
/// walk runs over the picks, as in ipa. Each other reading is pushed into a copy of the walk, then the next word's
/// pick, which gives that reading in context. Readings that become the same add up.
pub fn read_words(cache: &Cache, lang: &Language, s: &str, k: usize) -> Vec<Word> {
    let n = Composed::new(s).numbered(lang);
    let s = &*n.text;
    let nums = n.marks(0, s.len());
    let (tokens, keys) = scanned(s, lang, &nums);
    // A word holds at least BEAM readings, so the spreads hold about as many readings as the words of ipa.
    trim(&cache.spreads, CAP / k.max(BEAM));
    let guard = cache.spreads.read().unwrap_or_else(PoisonError::into_inner);
    let mut seen: FxHashMap<&str, u32> = FxHashMap::default();
    let mut have: Vec<Option<(Choices, Option<RunUnits>)>> = vec![];
    let mut missing: Vec<(u32, &str)> = vec![];
    let mut ids: Vec<u32> = Vec::with_capacity(tokens.len());
    for w in &keys {
        let w: &str = w;
        ids.push(*seen.entry(w).or_insert_with(|| {
            let e = guard.get(w).filter(|e| e.0 == k).map(|e| (e.1.clone(), e.2.clone()));
            if e.is_none() {
                missing.push((have.len() as u32, w));
            }
            have.push(e);
            have.len() as u32 - 1
        }));
    }
    drop(guard);
    if !missing.is_empty() {
        let got = map((missing.len() >= PAR).then(pool).flatten(), &missing, |&(_, w)| {
            let (dist, units) = lang.spread(w, k);
            (dist.0.into_iter().map(|(r, p)| (slot(lang, w, r), p)).collect::<Choices>(), units)
        });
        // The pick is the reading ipa gives, so ipa finds these words in its own map too.
        trim(&cache.words, CAP);
        let mut words = cache.words.write().unwrap_or_else(PoisonError::into_inner);
        for (&(_, w), (e, _)) in missing.iter().zip(&got) {
            words.entry(w.into()).or_insert_with(|| e[0].0.clone());
        }
        drop(words);
        let mut guard = cache.spreads.write().unwrap_or_else(PoisonError::into_inner);
        for (&(id, w), (e, units)) in missing.iter().zip(got) {
            guard.insert(w.into(), (k, Choices::clone(&e), units.clone()));
            have[id as usize] = Some((e, units));
        }
    }
    let (have, units): (Vec<Choices>, Vec<_>) = have.into_iter().map(|e| e.unwrap()).unzip();
    let pick = |j: usize| &have[ids[j] as usize][0];
    // The readings of each word in the sentence, the pick first: that of an ending written apart (apart), those of
    // a heteronym, else those of the word.
    let read: Vec<Vec<Read>> = (0..tokens.len())
        .map(|j| {
            let before = j.checked_sub(1).map(|i| (tokens[i].key_end, &pick(i).0.reading));
            let own = apart(lang, s, &tokens[j], &keys[j], before);
            if own.is_none()
                && let Some(list) = heteronym(lang, s, (&tokens[j], &pick(j).0), &nums)
            {
                return list.into_iter().map(|(r, p)| (r, lang.bits(&keys[j], r), p)).collect();
            }
            match own {
                Some(r) => vec![(r, lang.bits(&keys[j], r), 1.0)],
                None => have[ids[j] as usize].iter().map(|(e, p)| (&e.reading, e.bits, *p)).collect(),
            }
        })
        .collect();
    let span = |j: usize| (tokens[j].start, tokens[j].end);
    let mut ctx: Vec<Option<Packed>> = vec![None; tokens.len()];
    let mut others: Vec<Vec<(Packed, f64)>> = vec![vec![]; tokens.len()];
    let ends = n.ends(lang, 0, s.len());
    let mut walk = Walk::new(lang, &ends);
    for j in 0..tokens.len() {
        for &(a, bits, p) in read[j].iter().skip(1) {
            let mut fork = walk.clone();
            let (_, hold) = fork.push(s, j, span(j), &keys[j], a, bits);
            let r = match (hold, j + 1 < tokens.len()) {
                (false, _) => None,
                (true, true) => fork.push(s, j + 1, span(j + 1), &keys[j + 1], read[j + 1][0].0, read[j + 1][0].1).0,
                (true, false) => fork.finish(s),
            };
            others[j].push((r.and_then(|x| x.1).unwrap_or_else(|| a.clone()), p));
        }
        if let (Some((h, Some(r))), _) = walk.push(s, j, span(j), &keys[j], read[j][0].0, read[j][0].1) {
            ctx[h.k] = Some(r);
        }
    }
    if let Some((h, Some(r))) = walk.finish(s) {
        ctx[h.k] = Some(r);
    }
    // The words with their spans in s (the text read), moved to the caller's text by n.spans.
    let mut out = vec![];
    let word = |start, end, readings: Vec<(Packed, f64)>| {
        let mut readings = readings.into_iter().map(|(packed, p)| Reading { packed, p });
        let reading = readings.next().expect("Dist::new puts the pick first");
        Word { start, end, reading, alternatives: readings.collect() }
    };
    for (j, t) in tokens.iter().enumerate() {
        let (own, _, p) = read[j][0];
        if ctx[j].is_none() && own.is_empty() {
            continue;
        }
        // A run gives one word per unit, each with its own reading.
        if let (Some(runs), Some(us), true, None) = (&lang.runs, &units[ids[j] as usize], t.edge.is_some(), &ctx[j]) {
            for (start, end, readings) in runs.unit_words(s, t.start, t.end, us) {
                out.push(word(start, end, readings.0.clone()));
            }
            continue;
        }
        let end = past_dot(s, t.end, ctx[j].is_none() && pick(j).0.dot, &nums);
        let r = ctx[j].take().unwrap_or_else(|| own.clone());
        let (p, rest) = match lang.share(&keys[j], own, &r) {
            Some((p, other)) => (p, vec![(other, 1.0 - p)]),
            None => (p, std::mem::take(&mut others[j])),
        };
        let mark = |c| lang.joined_marks.contains(&c);
        if !lang.joined_marks.is_empty() && r.phones().any(|x| x.starts_with(mark)) {
            // One word on each side of the marks (것 and 이라고 of 것”이라고, shape.rs inner_mark).
            let mix: Vec<(Packed, f64)> = std::iter::once((r, p)).chain(rest).collect();
            let mut at = t.start;
            let sides = s[at..end].split_inclusive(mark).filter_map(|x| {
                let (word, start) = (x.trim_end_matches(mark), at);
                at += x.len();
                (!word.is_empty()).then_some((start, start + word.len()))
            });
            for (i, (start, end)) in sides.enumerate() {
                let side = |x: &Packed| {
                    let phones: Vec<&str> = x.phones().collect();
                    Packed::new(phones.split(|x| x.starts_with(mark)).nth(i).unwrap_or_default().iter())
                };
                let readings = Dist::new(side(&mix[0].0), p, mix.iter().map(|(x, p)| (side(x), *p)), k);
                out.push(word(start, end, readings.0));
            }
            continue;
        }
        let mix = std::iter::once((r.clone(), p)).chain(rest);
        out.push(word(t.start, end, Dist::new(r, p, mix, k).0));
    }
    n.spans(lang, out)
}

/// Byte offsets that cut s into at most n pieces, each at the first line break after its share of s where scan.rs
/// cut_at allows one, so the pieces read as the whole text.
fn cuts(s: &str, n: usize, cl: &Classes) -> Vec<usize> {
    let mut out = vec![0];
    for k in 1..n {
        // A \n byte is always a whole character, so any byte may start the search.
        let from = (s.len() * k / n).max(out[out.len() - 1] + 1);
        match (from..s.len()).find(|&i| s.as_bytes()[i] == b'\n' && cut_at(s, i, cl)) {
            Some(i) => out.push(i),
            None => break,
        }
    }
    out.push(s.len());
    out
}

/// The words of a text and their keys.
type Scanned<'a> = (Vec<Token>, Vec<Cow<'a, str>>);

/// The words of s and their keys. nums are the written numbers of s. With number marks (Runs::number_marks) the key of
/// a run carries, per number, the letters before its start and before its end.
fn scanned<'a>(s: &'a str, lang: &Language, nums: &[(usize, usize)]) -> Scanned<'a> {
    let tokens = scan(s, lang, nums);
    let nums = if lang.runs.as_ref().is_some_and(|r| r.number_marks()) { nums } else { &[] };
    let keys = tokens
        .iter()
        .map(|t| {
            let (a, b) = (t.key_start, t.key_end);
            let from = nums.partition_point(|x| x.1 <= a);
            let mut inside = nums[from..].iter().take_while(|x| x.0 < b && t.edge.is_some()).peekable();
            if inside.peek().is_none() {
                return t.key(s);
            }
            let letters = |i: usize| s[a..i.clamp(a, b)].chars().filter(|&c| !zero_width(c)).count() as u32;
            let mut key = t.key(s).into_owned();
            for x in inside {
                key.extend(
                    [x.0, x.1].map(|i| char::from_u32(NUMBER + letters(i)).expect("a run has at most LONG letters")),
                );
            }
            Cow::Owned(key)
        })
        .collect();
    (tokens, keys)
}

/// Replace the words of s by their cached readings in context, or return the words that are not cached yet. orig(a, b)
/// gives the caller's text for bytes a..b, numbers the ends of the written numbers.
fn chunk<'a, 'b>(
    lang: &Language,
    c: &FxHashMap<Box<str>, Slot>,
    s: &'a str,
    (tokens, keys): &Scanned<'a>,
    (nums, numbers): (&[(usize, usize)], &[usize]),
    orig: impl Fn(usize, usize) -> &'b str,
) -> Result<String, FxHashSet<Cow<'a, str>>> {
    let slots: Vec<&Slot> = keys.iter().filter_map(|w| c.get(w.as_ref())).collect();
    if slots.len() < keys.len() {
        return Err(keys.iter().filter(|w| !c.contains_key(w.as_ref())).cloned().collect());
    }
    let mut out = String::with_capacity(s.len() + s.len() / 2);
    let mut at = 0;
    let mut walk = Walk::new(lang, numbers);
    let mut prev: Option<(usize, &Packed)> = None;
    // Whether the word pushed last takes in the dot after it. A word that changes in context (Lady Di.) does not.
    let mut held_dot = false;
    for ((t, w), e) in tokens.iter().zip(keys).zip(slots) {
        let own = apart(lang, s, t, w, prev).or_else(|| heteronym(lang, s, (t, e), nums).map(|x| x[0].0));
        prev = Some((t.key_end, &e.reading));
        let (r, bits) = own.map_or((&e.reading, e.bits), |r| (r, lang.bits(w, r)));
        let (held, hold) = walk.push(s, 0, (t.start, t.end), w, r, bits);
        if let Some((h, r)) = held {
            out.push_str(orig(at, h.start));
            out.push_str(r.as_ref().unwrap_or(h.r).ipa());
            at = past_dot(s, h.end, r.is_none() && held_dot, nums);
        }
        held_dot = e.dot;
        if !hold && !r.is_empty() {
            out.push_str(orig(at, t.start));
            out.push_str(r.ipa());
            at = past_dot(s, t.end, e.dot, nums);
        }
    }
    if let Some((h, r)) = walk.finish(s) {
        out.push_str(orig(at, h.start));
        out.push_str(r.as_ref().unwrap_or(h.r).ipa());
        at = past_dot(s, h.end, r.is_none() && held_dot, nums);
    }
    out.push_str(orig(at, s.len()));
    Ok(out)
}

/// Reader::ipa: replace each word of s that has a reading by its phone string. Each round fills the pieces whose words
/// are all cached, then reads the missing words. The second round finishes, unless another call emptied the cache
/// meanwhile.
pub fn ipa(cache: &Cache, lang: &Language, s: &str) -> String {
    let n = Composed::new(s).numbered(lang);
    let s = &*n.text;
    let pool = (s.len() >= BIG).then(pool).flatten();
    let cut = cuts(s, pool.as_ref().map_or(1, |p| (4 * p.current_num_threads()).max(s.len() / BIG)), &lang.classes);
    let mut parts: Vec<Option<String>> = vec![None; cut.len() - 1];
    // A text in one piece is scanned once. The pieces of a big text are scanned in each round, to hold fewer words.
    let whole = (parts.len() == 1).then(|| scanned(s, lang, &n.marks(0, s.len())));
    trim(&cache.words, CAP);
    loop {
        let guard = cache.words.read().unwrap_or_else(PoisonError::into_inner);
        let (c, todo) = (&*guard, (0..parts.len()).filter(|&k| parts[k].is_none()).collect::<Vec<_>>());
        let got: Vec<Result<String, FxHashSet<Cow<str>>>> = map(pool, &todo, |&k| {
            let piece = &s[cut[k]..cut[k + 1]];
            let orig = |a: usize, b: usize| n.orig(cut[k] + a, cut[k] + b);
            let (nums, ends) = (n.marks(cut[k], cut[k + 1]), n.ends(lang, cut[k], cut[k + 1]));
            match &whole {
                Some(x) => chunk(lang, c, piece, x, (&nums, &ends), orig),
                None => chunk(lang, c, piece, &scanned(piece, lang, &nums), (&nums, &ends), orig),
            }
        });
        drop(guard);
        let mut sets = vec![];
        for (&k, r) in todo.iter().zip(got) {
            match r {
                Ok(x) => parts[k] = Some(x),
                Err(m) => sets.push(m),
            }
        }
        let missing: Vec<Cow<str>> = sets.into_iter().flatten().collect::<FxHashSet<_>>().into_iter().collect();
        if missing.is_empty() {
            break;
        }
        // The missing words with their set bits, on the pool if there are at least PAR of them.
        let read = map((missing.len() >= PAR).then(self::pool).flatten(), &missing, |w| slot(lang, w, lang.word(w)));
        let mut guard = cache.words.write().unwrap_or_else(PoisonError::into_inner);
        guard.reserve(missing.len());
        for (w, e) in missing.iter().zip(read) {
            guard.insert(w.as_ref().into(), e);
        }
    }
    parts.into_iter().map(|x| x.unwrap()).collect()
}

#[cfg(all(test, feature = "models"))]
mod tests {
    /// The cases of a language, joined by blank lines, read as each alone, in one piece and cut into many.
    #[test]
    fn pieces_read_as_the_whole() {
        let table = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/cases.tsv")).unwrap();
        for lang in crate::LANGUAGES {
            let rows = table.lines().filter_map(|x| x.strip_prefix(lang)?.strip_prefix('\t')?.split_once('\t'));
            let (text, want): (Vec<&str>, Vec<&str>) = rows.unzip();
            let [text, want] = [text, want].map(|x| x.join("\n\n").replace("\\r", "\r").replace("\\n", "\n"));
            let r = crate::Reader::language(lang).unwrap();
            let cut = super::cuts(&text, 499, &r.lang.classes);
            assert!(cut.len() > 50, "{lang} {}", cut.len());
            for cut in [vec![0, text.len()], cut] {
                let got: String = cut.windows(2).map(|w| r.ipa(&text[w[0]..w[1]])).collect();
                let wrong = got.split("\n\n").zip(want.split("\n\n")).find(|x| x.0 != x.1);
                assert!(got == want, "{lang}, {} pieces: {wrong:?}", cut.len() - 1);
            }
        }
    }

    /// nfc_start agrees with the quick check. Composed gives the NFC of random texts, with a map back that keeps the
    /// order of the bytes, and the caller's text before each split composes to the text before it.
    #[test]
    fn composed_is_nfc() {
        use super::{Composed, nfc_start};
        use unicode_normalization::char::canonical_combining_class;
        use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};
        for c in (0..0x110000).filter_map(char::from_u32).filter(|&c| nfc_start(c)) {
            assert!(canonical_combining_class(c) == 0 && is_nfc_quick(std::iter::once(c)) == IsNormalized::Yes);
        }
        let marks = "\u{301}\u{308}\u{323}\u{302}\u{30a}\u{3099}\u{309a}";
        let pool: Vec<char> =
            format!("aeAÄé {marks}かはぱ\u{1100}\u{1161}\u{11a8}가x.\u{212a}\u{2000}\u{f900}").chars().collect();
        let mut x: u64 = 0x2545F4914F6CDD1D;
        for _ in 0..20_000 {
            let s: String = (0..x % 9)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    pool[x as usize % pool.len()]
                })
                .collect();
            let n = Composed::new(&s);
            assert_eq!(*n.text, s.nfc().collect::<String>(), "{s:?}");
            for up in [false, true] {
                let at: Vec<usize> =
                    n.text.char_indices().map(|c| n.at(c.0, up)).chain([n.at(n.text.len(), up)]).collect();
                assert!(at.windows(2).all(|w| w[0] <= w[1]) && at[0] == 0 && at[at.len() - 1] == s.len(), "{s:?}");
            }
            let ends = n.changed.iter().flat_map(|x| [(x[0], x[2]), (x[1], x[3])]);
            for (t, q) in ends {
                assert_eq!(s[..q].nfc().collect::<String>(), n.text[..t], "{s:?}");
            }
        }
    }
}
