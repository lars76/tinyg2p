//! The WebAssembly binding of tinyg2p for the npm package. Model wraps tinyg2p::G2P. index.js builds the G2P class
//! on it.

use serde::Serialize;
use tinyg2p::G2P;
use wasm_bindgen::prelude::*;

/// A reader for one language model.
#[wasm_bindgen]
pub struct Model(G2P);

/// A word of read, as the npm package returns it.
#[derive(Serialize)]
struct Word<'a> {
    start: usize,
    end: usize,
    ipa: &'a str,
    phones: Vec<&'a str>,
    p: f64,
    alternatives: Vec<Word<'a>>,
}

fn word((start, end): (usize, usize), w: &tinyg2p::Word) -> Word<'_> {
    let alternatives = w.alternatives.iter().map(|x| word((start, end), x)).collect();
    Word { start, end, ipa: w.ipa(), phones: w.phones(), p: w.p, alternatives }
}

// The RangeError of JavaScript, for a k out of range.
#[wasm_bindgen]
extern "C" {
    type RangeError;
    #[wasm_bindgen(constructor)]
    fn new(message: &str) -> RangeError;
}

#[wasm_bindgen]
impl Model {
    /// Parse model, the bytes of a `<L>.model.gz` file after gunzip.
    #[wasm_bindgen(constructor)]
    pub fn new(model: &[u8]) -> Result<Model, JsError> {
        Ok(Model(G2P::from_bytes(model)?))
    }

    /// The tag of the model that reads the foreign words of this model (tinyg2p::G2P::foreign).
    pub fn foreign(&self) -> Option<String> {
        self.0.foreign().map(str::to_string)
    }

    /// Read the foreign words with the model of other from now on (tinyg2p::G2P::read_foreign).
    #[wasm_bindgen(js_name = readForeign)]
    pub fn read_foreign(&self, other: &Model) -> Result<(), JsError> {
        Ok(self.0.read_foreign(&other.0)?)
    }

    /// s with each word and number that has a reading replaced by its phone string in context.
    pub fn ipa(&self, s: &str) -> String {
        self.0.ipa(s)
    }

    /// The words of s as a JSON array of {start, end, ipa, phones, p, alternatives}, start and end in UTF-16 code
    /// units as JavaScript counts them (tinyg2p::G2P::read).
    pub fn read(&self, s: &str, k: f64) -> Result<String, JsValue> {
        let (mut byte, mut unit) = (0, 0);
        let mut at = |b: usize| {
            unit += s[byte..b].encode_utf16().count();
            byte = b;
            unit
        };
        let words = self.0.read_number(s, k).map_err(|e| RangeError::new(&e.to_string()))?;
        let out: Vec<Word> = words.iter().map(|w| word((at(w.start), at(w.end)), w)).collect();
        Ok(serde_json::to_string(&out).map_err(JsError::from)?)
    }
}
