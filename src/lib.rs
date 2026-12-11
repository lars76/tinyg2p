//! Fast, small and accurate grapheme-to-phoneme conversion: text to IPA, for German, English (American and
//! British), French, Spanish, Italian, Brazilian Portuguese and Korean. A [`Reader`] holds one language model.
//!
//! With the feature `models`, the shipped models are in the crate:
//!
//! ```
//! # #[cfg(feature = "models")] {
//! let g2p = tinyg2p::Reader::language("de-DE").unwrap();
//! assert_eq!(g2p.ipa("Das Krankenhaus ist groß."), "das ˈkʁaŋkənhaʊs ɪst ˈɡʁoːs.");
//! // Each word with up to k readings, the one ipa gives first, and their probabilities.
//! let words = g2p.read("Das Klangvolumen", 3).unwrap();
//! assert_eq!(words[1].reading.ipa(), "ˈklaŋvoluːmən");
//! let others: Vec<&str> = words[1].alternatives.iter().map(|r| r.ipa()).collect();
//! assert_eq!(others, ["klaŋvoˈluːmən", "ˈklaŋfoluːmən"]);
//! # }
//! ```
//!
//! Without it, [`Reader::new`] takes the bytes of a model file, gunzipped (`tinyg2p/models/*.model.json.gz` in the
//! repository).

mod compounds;
mod context;
mod crf;
mod dist;
mod features;
mod load;
#[cfg(feature = "python")]
mod python;
mod text;
mod word;

use std::sync::Arc;
use text::Cache;
pub use text::{Reading, Word};
use word::Language;

/// A reader for one language model. It caches every word that read and ipa have read.
pub struct Reader {
    lang: Arc<Language>,
    cache: Cache,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader").finish_non_exhaustive()
    }
}

impl Reader {
    /// Parse model, the UTF-8 bytes of a `<L>.model.json.gz` file after gunzip. The error says what is malformed.
    pub fn new(model: &[u8]) -> Result<Reader, Error> {
        let lang = std::str::from_utf8(model).map_err(|e| e.to_string()).and_then(load::language).map_err(Error)?;
        Ok(Reader { lang: Arc::new(lang), cache: Cache::default() })
    }

    /// The reader of the shipped model of lang, one of LANGUAGES.
    #[cfg(feature = "models")]
    pub fn language(lang: &str) -> Result<Reader, Error> {
        use std::io::Read;
        let i = LANGUAGES
            .iter()
            .position(|&x| x == lang)
            .ok_or_else(|| Error(format!("unknown language {lang:?}, expected one of {}", LANGUAGES.join(", "))))?;
        let mut model = vec![];
        flate2::read::GzDecoder::new(MODELS[i]).read_to_end(&mut model).map_err(|e| Error(e.to_string()))?;
        Reader::new(&model)
    }

    /// A reader on the same model with an empty cache.
    pub fn fork(&self) -> Reader {
        Reader { lang: self.lang.clone(), cache: Cache::default() }
    }

    /// Empty the cache without freeing it, for a reader inherited through fork (text.rs Cache::forget).
    #[doc(hidden)]
    pub fn forget(&mut self) {
        self.cache.forget();
    }

    /// s with each word that has a reading replaced by its phone string in context. Everything else stays as it was.
    ///
    /// A text of 1 MiB or more is read in pieces on all cores, cut at blank lines and sentence ends, so the result is
    /// the same as in one piece.
    pub fn ipa(&self, s: &str) -> String {
        text::ipa(&self.cache, &self.lang, s).concat()
    }

    /// The words of s that have a reading, each with its reading in context (the reading ipa gives) and at most k - 1
    /// other readings, with their probabilities. A k of 0 or above [`MAX_K`] is an error. New words are read on
    /// all cores if there are at least 64 of them. The cache keeps the readings of one k: a call with another k reads
    /// every word again, so keep one k per reader.
    pub fn read(&self, s: &str, k: usize) -> Result<Vec<Word>, Error> {
        self.read_number(s, k as f64)
    }

    /// read with k as Python and JS pass it, a number of any size. The one check of k for the three APIs.
    #[doc(hidden)]
    pub fn read_number(&self, s: &str, k: f64) -> Result<Vec<Word>, Error> {
        if k.fract() != 0.0 || !(1.0..=MAX_K as f64).contains(&k) {
            return Err(Error(format!("k must be an integer from 1 to {MAX_K}")));
        }
        Ok(text::read_words(&self.cache, &self.lang, s, k as usize))
    }
}

/// The largest k of read. The cost of a word grows about with the square of k.
pub const MAX_K: usize = 100;

/// A model that cannot be read, an unknown language or a k out of range. The message says what is wrong.
#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

// The shipped models, each tag written once. MODELS[i] is the model of LANGUAGES[i].
macro_rules! models {
    ($($tag:literal),*) => {
        #[cfg(feature = "models")]
        const MODELS: &[&[u8]] = &[$(include_bytes!(concat!("../tinyg2p/models/", $tag, ".model.json.gz"))),*];
        /// The language tags of the shipped models.
        #[cfg(feature = "models")]
        pub const LANGUAGES: [&str; MODELS.len()] = [$($tag),*];
    };
}
models!["de-DE", "en-GB", "en-US", "es-ES", "fr-FR", "it-IT", "ko-KR", "pt-BR"];
