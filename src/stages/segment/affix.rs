//! Affix rules: a word cut at a written mark into a host and an ending or a clitic.

use crate::dist::Mode;
use crate::model::Language;
use crate::packed::Packed;
use crate::stages::context::{Action, Bound, Prev};
use crate::stages::join::onset;

impl Language {
    /// The reading of a word of capitals with an ending (UK's, LLMs), or of a word with an ending with an apostrophe
    /// (Putin's), or None. The ending takes its form for the last phone of the host.
    pub(crate) fn ending<M: Mode>(&self, m: &M, written: &str) -> Option<M::R> {
        let (cut, letters, ending) = self.endings.iter().find_map(|ending| {
            let e = &ending.key;
            let cut = written.len().checked_sub(e.len())?;
            if cut == 0 || !written.is_char_boundary(cut) {
                return None;
            }
            let tail = &written[cut..];
            let letters = e.chars().all(char::is_alphabetic);
            // An ending of letters (s) matches as written, so ITS is not split. One with an apostrophe matches in any
            // case (UK'S).
            let same = if letters { tail == e } else { tail.to_lowercase() == *e };
            same.then_some((cut, letters, ending))
        })?;
        let host = &written[..cut];
        // As and Is stay words.
        if letters && host.chars().count() < 2 {
            return None;
        }
        // A host of capitals reads by its entry, else by its letter names. Another host needs a stressed reading, so a
        // weak form is no host (a's, it's).
        let h = if host.chars().all(char::is_uppercase) {
            m.sure(self.exceptions.get(host).cloned().or_else(|| self.spell(host, 1))?)
        } else if !letters {
            Some(self.entry(host).cloned().map_or_else(|| self.reading(m, host), |x| m.sure(x)))
                .filter(|h| self.marks.marked(m.pick(h)))?
        } else {
            return None;
        };
        m.push(&[h], |x| Some(self.join(&[x[0].clone(), self.ending_form(ending, &x[0])?.clone()])))
    }

    /// The reading of a word with a clitic, or None. Host and rest are read with reading.
    pub(crate) fn clitic<M: Mode>(&self, m: &M, normal: &str) -> Option<M::R> {
        // A proclitic up to the first apostrophe, then the reading of the rest (qu'un k ɛ̃).
        if let Some(i) = normal.find('\'').filter(|&i| i + 1 < normal.len())
            && let Some(c) = self.clitics.get(&normal[..=i].to_lowercase())
        {
            return m.push(&[self.reading(m, &normal[i + 1..])], |x| {
                let rest = &x[0];
                let phones: Vec<&str> = rest.phones().collect();
                // A mark at the start of the rest moves before the onset of the whole (Italian l'anima lˈanima).
                let Some(mark) = phones.first().filter(|p| self.marks.is(p)) else {
                    return (!rest.is_empty()).then(|| self.join(&[c.clone(), rest.clone()]));
                };
                let mut flat: Vec<&str> = c.phones().chain(phones[1..].iter().copied()).collect();
                let at = (c.phones().count()..flat.len()).find(|&q| self.crf.spelling.vowel(flat[q]))?;
                let vowels = &self.crf.spelling.vowel_phones;
                flat.insert(onset(&flat, at, 0, &self.stress_onsets, vowels), mark);
                Some(Packed::new(&flat))
            });
        }
        // A hyphen word that is an enclitic without its hyphen (va t-il t i l).
        if normal.contains('-')
            && let Some(c) = self.clitics.get(&format!("-{}", normal.to_lowercase()))
        {
            return Some(m.sure(c.clone()));
        }
        // Else the host before the longest enclitic at the end. None if the host reads empty.
        let (i, c) = normal
            .match_indices('-')
            .filter(|&(i, _)| i > 0)
            .find_map(|(i, _)| self.clitics.get(&normal[i..].to_lowercase()).map(|c| (i, c)))?;
        let (key, host) = (&normal[..i], self.reading(m, &normal[..i]));
        if m.pick(&host).is_empty() {
            return None;
        }
        // When a context rule of the hyphen gap fires, the host takes its form (est-il), or both take the phones of a
        // pair map (diz-se).
        m.push(&[host], |x| {
            let (mut host, mut clitic) = (x[0].clone(), c.clone());
            let mut form = false;
            match self.context.decide(
                Prev::At(Bound::Break),
                self.bits(key, &host).0,
                Bound::Clitic,
                Some(self.bits(&normal[i + 1..], c).1),
                false,
            ) {
                Some(Action::Form(k)) => {
                    host = self.take(key, &host, k).unwrap_or(host);
                    form = true;
                }
                Some(Action::Pair(k)) => {
                    let marks = &self.marks;
                    if let Some((a, b)) = self.context.pair(k, marks, &host, c)
                        && let Some(h) = marks.rewrite(&host, a, true)
                        && let Some(t) = marks.rewrite(c, b, false)
                    {
                        (host, clitic) = (h, t);
                    }
                }
                Some(Action::Keep) | None => {}
            }
            // The host keeps the vowel of its last vowel letter as the CRF reads it with the enclitic (join.rs).
            if let Some(h) = self.kept_before_ending(key, &x[0], &host, form, &normal[i..], &clitic) {
                return Some(self.join(&[h, clitic]));
            }
            let kept = self.kept_vowel(key, &host, &normal[i..], &clitic);
            Some(self.join(&[host, kept, clitic]))
        })
    }
}
