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
                // A mark at the start of the rest moves before the onset of the whole (l'anima lˈanima).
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
        m.push(&[host], |x| {
            let (host, clitic) = self.link(key, &x[0], &normal[i..], c, Bound::Clitic);
            Some(self.join(&[host, clitic]))
        })
    }

    /// The readings that a host and what follows its hyphen take together: the host its form when the two are a phrase
    /// (Nations-Unies) or a context rule of gap fires (est-il), or both the phones of a pair map (diz-se). Then the
    /// host keeps the vowel of its last vowel letter as the CRF reads it before the next part (join.rs). next_key
    /// starts with the hyphen.
    pub(crate) fn link(&self, key: &str, r: &Packed, next_key: &str, next: &Packed, gap: Bound) -> (Packed, Packed) {
        let (mut host, mut form) = (r.clone(), false);
        let bits = (self.bits(key, r).0, self.bits(&next_key[1..], next).1);
        let phrase = gap == Bound::Space && self.phrase(key, next_key);
        let action = self.context.decide(Prev::At(Bound::Break), bits.0, gap, Some(bits.1), false);
        match if phrase { Some(Action::Form(0)) } else { action } {
            Some(Action::Form(k)) => {
                host = self.take(key, r, k).unwrap_or(host);
                form = true;
            }
            Some(Action::Pair(k)) => {
                let marks = &self.marks;
                if let Some((a, b)) = self.context.pair(k, marks, r, next)
                    && let Some(h) = marks.rewrite(r, a, true)
                    && let Some(n) = marks.rewrite(next, b, false)
                {
                    return (h, n);
                }
            }
            Some(Action::Keep) | None => {}
        }
        (self.kept_vowel(key, r, &host, form, next_key, next).unwrap_or(host), next.clone())
    }
}
