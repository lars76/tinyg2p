//! The WebAssembly binding of tinyg2p for the npm package. Model wraps tinyg2p::Reader. index.js builds the G2P class
//! on it.

use serde::Serialize;
use tinyg2p::{Reader, Reading};
use wasm_bindgen::prelude::*;

/// A reader for one language model.
#[wasm_bindgen]
pub struct Model(Reader);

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

fn word<'a>((start, end): (usize, usize), r: &'a Reading, alternatives: Vec<Word<'a>>) -> Word<'a> {
    Word { start, end, ipa: r.ipa(), phones: r.phones(), p: r.p, alternatives }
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
        Ok(Model(Reader::new(model)?))
    }

    /// The tags of the models that read the foreign words of this model (tinyg2p::Reader::foreign).
    pub fn foreign(&self) -> Vec<String> {
        self.0.foreign().into_iter().map(str::to_string).collect()
    }

    /// Read the foreign words of tag with the model of other from now on (tinyg2p::Reader::read_foreign).
    #[wasm_bindgen(js_name = readForeign)]
    pub fn read_foreign(&self, tag: &str, other: &Model) -> Result<(), JsError> {
        Ok(self.0.read_foreign(tag, &other.0)?)
    }

    /// s with each word and number that has a reading replaced by its phone string in context.
    pub fn ipa(&self, s: &str) -> String {
        self.0.ipa(s)
    }

    /// The words of s as a JSON array of {start, end, ipa, phones, p, alternatives}, start and end in UTF-16 code
    /// units as JavaScript counts them (tinyg2p::Reader::read).
    pub fn read(&self, s: &str, k: f64) -> Result<String, JsValue> {
        let (mut byte, mut unit) = (0, 0);
        let mut at = |b: usize| {
            unit += s[byte..b].encode_utf16().count();
            byte = b;
            unit
        };
        let words = self.0.read_number(s, k).map_err(|e| RangeError::new(&e.to_string()))?;
        let out: Vec<Word> = words
            .iter()
            .map(|w| {
                let span = (at(w.start), at(w.end));
                let alternatives = w.alternatives.iter().map(|x| word(span, x, vec![])).collect();
                word(span, &w.reading, alternatives)
            })
            .collect();
        Ok(serde_json::to_string(&out).map_err(JsError::from)?)
    }
}
