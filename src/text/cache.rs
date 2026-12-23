//! The reading cache: key to packed reading and set bits (context.rs), and for read key to its readings with
//! probabilities (dist.rs). Its locks are never held while words are read.

use crate::model::runs::RunUnits;
use crate::packed::Packed;
use crate::stages::context::Bits;
use rustc_hash::FxHashMap;
use std::sync::{Arc, PoisonError, RwLock};

/// A cache entry: the reading, its set bits as (target, next) (Language::bits), whether it takes in the dot at the end
/// of its key (text/mod.rs slot), and its row in the heteronyms if its reading depends on the sentence.
#[derive(Clone)]
pub struct Slot {
    pub(crate) reading: Packed,
    pub(crate) bits: (Bits, Bits),
    pub(crate) dot: bool,
    pub(crate) heteronym: Option<u32>,
}

/// The readings of one key for read, each with its probability, the pick first (dist.rs Dist).
pub(crate) type Choices = Arc<[(Slot, f64)]>;

/// The cache entries by key (words, for ipa and the context walk), and the readings for read with k = n (spreads).
/// Behind read-write locks, so calls on several threads look words up at the same time.
#[derive(Default)]
pub struct Cache {
    pub(crate) words: RwLock<FxHashMap<Box<str>, Slot>>,
    pub(crate) spreads: RwLock<FxHashMap<Box<str>, SpreadSlot>>,
}

impl Cache {
    /// Forget every reading.
    pub(crate) fn clear(&self) {
        *self.words.write().unwrap_or_else(PoisonError::into_inner) = FxHashMap::default();
        *self.spreads.write().unwrap_or_else(PoisonError::into_inner) = FxHashMap::default();
    }
}

/// The readings of a key for read with k = n: n, the readings, and for a run its units (Runs::read_units).
type SpreadSlot = (usize, Choices, Option<RunUnits>);

/// Empty m if it holds more than cap words.
pub(crate) fn trim<V>(m: &RwLock<FxHashMap<Box<str>, V>>, cap: usize) {
    if m.read().unwrap_or_else(PoisonError::into_inner).len() > cap {
        let mut c = m.write().unwrap_or_else(PoisonError::into_inner);
        if c.len() > cap {
            *c = FxHashMap::default();
        }
    }
}
