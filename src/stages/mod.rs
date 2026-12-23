//! The stages of a reading: scan (text to tokens), shape (what kind of piece), segment (cut into pieces), lookup
//! (the exception list), guess (the letter CRF), join (one reading from parts) and context (between words). The file
//! headers number them in this order. The numbers name the concerns, not the order of calls: the rules of shape.rs
//! call lookup, segment and join where they need them.
//!
//! heteronym picks the reading of a word by its sentence, before the context rules.
//!
//! word and spread read one token by the priority list of shape.rs.

pub(crate) mod context;
pub(crate) mod guess;
pub(crate) mod heteronym;
pub(crate) mod join;
pub(crate) mod lookup;
pub(crate) mod scan;
pub(crate) mod segment;
pub(crate) mod shape;

use crate::dist::{Dist, Fast, Spread};
use crate::model::Language;
use crate::packed::Packed;

impl Language {
    /// Read one word. raw is a cache key (scan.rs Token::key), so it may carry dots and marks.
    pub fn word(&self, raw: &str) -> Packed {
        self.reading(&Fast, raw)
    }

    /// The n most probable readings of a word as word reads it, with their probabilities (dist.rs).
    pub fn spread(&self, raw: &str, n: usize) -> Dist {
        self.reading(&Spread(n), raw)
    }
}
