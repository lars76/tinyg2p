//! The value type of a reading (Packed): the phones in one shared allocation.

use std::sync::Arc;

/// A reading in one shared allocation: the phones as one string, then one character per phone with its byte length
/// (length), then two with the byte length of the string, high part first (HALF).
#[derive(Clone)]
pub struct Packed(Arc<str>);

/// The longest phone in bytes that a character can store (length).
pub(crate) const MAX: usize = 0x10F800;

/// The byte length of a reading is stored as its quotient and its remainder by HALF.
const HALF: usize = 0x8000;

/// The character that stores the byte length n: the code n, or n + 0x800 from 0xD800 on, past the surrogate codes,
/// which are no characters. No phone reaches MAX bytes (the assert at load.rs PHONES).
fn length(n: usize) -> char {
    let code = if n < 0xD800 { n } else { n + 0x800 };
    char::from_u32(code as u32).filter(|_| n < MAX).expect("a phone of fewer than MAX bytes")
}

/// The byte length that the character c stores (length).
fn bytes(c: char) -> usize {
    let code = c as usize;
    if code < 0xD800 { code } else { code - 0x800 }
}

impl std::fmt::Debug for Packed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Packed").field(&self.ipa()).finish()
    }
}

impl Packed {
    /// The reading of phones, which are walked more than once. The string is sized once: a length takes at most 4
    /// bytes.
    pub(crate) fn new<S: AsRef<str>>(phones: impl IntoIterator<Item = S, IntoIter: Clone>) -> Packed {
        let phones = phones.into_iter();
        let (n, k) = phones.clone().fold((0, 0), |(n, k), x| (n + x.as_ref().len(), k + 1));
        let mut s = String::with_capacity(n + 4 * (k + 2));
        phones.clone().for_each(|x| s.push_str(x.as_ref()));
        s.extend(phones.map(|x| x.as_ref().len()).chain([n / HALF, n % HALF]).map(length));
        Packed(s.into())
    }

    /// The reading without phones.
    pub(crate) fn empty() -> Packed {
        Packed::new([""; 0])
    }

    pub fn is_empty(&self) -> bool {
        self.0.len() == 2
    }

    pub fn ipa(&self) -> &str {
        let mut ends = self.0.chars().rev().map(bytes);
        let low = ends.next().unwrap();
        &self.0[..ends.next().unwrap() * HALF + low]
    }

    /// The phones, without a copy.
    pub fn phones(&self) -> Phones<'_> {
        let s = self.ipa();
        let mut lens = self.0[s.len()..].chars();
        lens.nth_back(1);
        Phones { s, lens }
    }
}

/// The phones of a reading (Packed::phones): the part of the ipa string not yet given and the lengths of its phones.
#[derive(Clone)]
pub struct Phones<'a> {
    s: &'a str,
    lens: std::str::Chars<'a>,
}

impl<'a> Iterator for Phones<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let (p, rest) = self.s.split_at(bytes(self.lens.next()?));
        self.s = rest;
        Some(p)
    }
}

impl DoubleEndedIterator for Phones<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        let (rest, p) = self.s.split_at(self.s.len() - bytes(self.lens.next_back()?));
        self.s = rest;
        Some(p)
    }
}

#[cfg(test)]
mod tests {
    /// A phone or reading of 0xD800 to 0xDFFF bytes is stored past the surrogates.
    #[test]
    fn lengths_past_the_surrogates() {
        let (a, half) = ("a".repeat(0xD800), "b".repeat(0x6C00));
        for phones in [vec![], vec![&a[..]], vec![&half[..], &half[..]], vec!["ab"; 0xD800 / 2], vec!["ab"; 0x90000]] {
            let p = super::Packed::new(&phones);
            assert_eq!(p.phones().collect::<Vec<_>>(), phones);
            assert_eq!(p.ipa(), phones.concat());
        }
    }
}
