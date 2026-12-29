//! Fast, small and accurate grapheme-to-phoneme conversion: text to IPA for 11 languages. A [`G2P`] holds one
//! language model.
//!
//! With the feature `models`, the shipped models are in the crate:
//!
//! ```
//! # #[cfg(feature = "models")] {
//! let g2p = tinyg2p::G2P::load("de-DE").unwrap();
//! assert_eq!(g2p.ipa("Das Krankenhaus ist groß."), "das ˈkʁaŋkənhaʊs ɪst ˈɡʁoːs.");
//! // Each word with up to k readings, the one ipa gives first, and their probabilities.
//! let words = g2p.read("Das Klangvolumen", 3).unwrap();
//! assert_eq!(words[1].ipa(), "ˈklaŋvoluːmən");
//! let others: Vec<&str> = words[1].alternatives.iter().map(|r| r.ipa()).collect();
//! assert_eq!(others, ["klaŋvoˈluːmən", "ˈklaŋfoluːmən"]);
//! # }
//! ```
//!
//! Without it, [`G2P::from_bytes`] takes the bytes of a model file, gunzipped (`tinyg2p/models/*.model.gz` in the
//! repository).

mod dist;
mod model;
mod packed;
#[cfg(feature = "python")]
mod python;
mod stages;
mod text;

use model::Language;
use model::load;
use std::sync::Arc;
use text::Cache;
pub use text::Word;

/// The reader of one language model. It caches every word that read and ipa have read.
pub struct G2P {
    lang: Arc<Language>,
    cache: Cache,
}

impl std::fmt::Debug for G2P {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("G2P").finish_non_exhaustive()
    }
}

impl G2P {
    /// Parse model, the bytes of a model file (`<L>.model.gz`) after gunzip: UTF-8 JSON text, followed by a NUL
    /// and the parts that its fields name. The error says what is malformed.
    pub fn from_bytes(model: &[u8]) -> Result<G2P, Error> {
        Ok(G2P { lang: Arc::new(load::file(model).map_err(Error)?), cache: Cache::default() })
    }

    /// The reader of the shipped model of lang, one of LANGUAGES, with the shipped model of its foreign words.
    #[cfg(feature = "models")]
    pub fn load(lang: &str) -> Result<G2P, Error> {
        use std::io::Read;
        let i = LANGUAGES
            .iter()
            .position(|&x| x == lang)
            .ok_or_else(|| Error(format!("unknown language {lang:?}, expected one of {}", LANGUAGES.join(", "))))?;
        let mut model = vec![];
        flate2::read::GzDecoder::new(MODELS[i]).read_to_end(&mut model).map_err(|e| Error(e.to_string()))?;
        let r = G2P::from_bytes(&model)?;
        if let Some(tag) = r.foreign() {
            r.read_foreign(&G2P::load(tag)?)?;
        }
        Ok(r)
    }

    /// The tag of the model that reads the foreign words of this model, such as Latin words in Mandarin text. It reads
    /// them once given to read_foreign.
    pub fn foreign(&self) -> Option<&str> {
        self.lang.foreign.as_ref().map(|x| &*x.tag)
    }

    /// Read the foreign words with the model of other from now on. Empties the cache. An error if the model names none,
    /// one was given already, or other has foreign words itself. The model does not know its language, so a wrong one is no
    /// error.
    pub fn read_foreign(&self, other: &G2P) -> Result<(), Error> {
        let x = self.lang.foreign.as_ref().ok_or_else(|| Error("the model has no foreign words".into()))?;
        if other.foreign().is_some() {
            return Err(Error("a model with foreign words of its own cannot read those of another".into()));
        }
        x.reader.set(other.lang.clone()).map_err(|_| Error(format!("the model of {} was given already", x.tag)))?;
        self.cache.clear();
        Ok(())
    }

    /// A reader on the same model with an empty cache.
    pub fn fork(&self) -> G2P {
        G2P { lang: self.lang.clone(), cache: Cache::default() }
    }

    /// Empty the cache without freeing its entries, for a cache inherited through fork. Freeing would write to every
    /// entry, so the child would copy the shared pages of the parent. No lock is taken, as the parent may have held it
    /// at the fork.
    #[cfg(feature = "python")]
    pub(crate) fn forget(&mut self) {
        std::mem::forget(std::mem::take(&mut self.cache));
    }

    /// s with each word and number that has a reading replaced by its phone string in context. The dot of an
    /// abbreviation inside a sentence is dropped, and in an unspaced script a space parts two words that touch.
    /// Everything else stays as it was. Text typed in NFD reads as the same text in NFC.
    ///
    /// A text of 1 MiB or more is read in pieces on all cores, cut at blank lines and sentence ends, so the result is
    /// the same as in one piece.
    pub fn ipa(&self, s: &str) -> String {
        text::ipa(&self.cache, &self.lang, s)
    }

    /// The words of s that have a reading, each with the reading ipa gives and at most k - 1 others, with their
    /// probabilities. A k of 0 or above [`MAX_K`] is an error. The cache keeps the readings of one k, so keep one k per
    /// reader.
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
        const MODELS: &[&[u8]] = &[$(include_bytes!(concat!("../tinyg2p/models/", $tag, ".model.gz"))),*];
        /// The language tags of the shipped models.
        #[cfg(feature = "models")]
        pub const LANGUAGES: &[&str] = &[$($tag),*];
    };
}
models!["de-DE", "en-GB", "en-US", "es-ES", "fr-FR", "it-IT", "ja-JP", "ko-KR", "pt-BR", "yue-HK", "zh-CN"];
