//! The known words: lower-case words whose reading by the CRF and the segmenter was checked against the dictionary in
//! training, so it is nearly sure (RIGHT). They are a Bloom filter, bits of a hash of each word: a known word always
//! passes, another one by chance in about 1 of 120 cases. A known hyphen word has a hyphen before it there.

/// The probability of the reading of a known word: the share of them that is right in text.
pub(crate) const RIGHT: f64 = 0.999;

/// The bits of each word in the filter.
const TESTS: u64 = 7;

/// The filter as bytes, the lowest bit first. Empty for a language without one.
pub struct Known(pub(crate) Vec<u8>);

impl Known {
    /// Whether all bits of w are set. Bit i of a word is high + i * low of its FNV-1a hash, mixed once more.
    pub(crate) fn holds(&self, w: &[char]) -> bool {
        let h = w.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &c| (h ^ u64::from(c)).wrapping_mul(0x100_0000_01b3));
        let h = (h ^ h >> 32).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let bit = |i: u64| ((h >> 32) + i * (h & 0xffff_ffff | 1)) % (self.0.len() as u64 * 8);
        !self.0.is_empty() && (0..TESTS).map(bit).all(|i| self.0[(i / 8) as usize] >> (i % 8) & 1 == 1)
    }
}
