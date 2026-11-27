//! The inference extension tinyg2p._core. It holds one class, Core, which reads words and texts with one loaded model.
//! The reading flow is load.rs (model file to Language), word.rs (one word: exceptions, letter names, clitics, CRF,
//! compound split, stress mark), crf.rs and features.rs (the CRF and its keys), compounds.rs (the compound segmenter),
//! context.rs (the context rules between words) and text.rs (word scan, cache, context walk, threads).

mod compounds;
mod context;
mod crf;
mod features;
mod load;
mod text;
mod word;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyList, PyString, PyTuple};
use std::sync::Arc;
use text::Cache;
use word::Language;

/// A reader for one language model.
///
/// Core(model) parses model, the UTF-8 bytes of a `<L>.model.json.gz` file after gunzip, and raises ValueError if the
/// file is malformed. A Core caches every word that read and ipa have read, and records the process id it was made
/// in. After a fork the Python wrapper calls fork() to get a Core with the same model and an empty cache.
#[pyclass(frozen, module = "tinyg2p._core")]
struct Core {
    lang: Arc<Language>,
    pid: u32,
    cache: Cache,
}

impl Drop for Core {
    fn drop(&mut self) {
        // A Core dropped in a forked child holds the cache the parent filled. Cache::forget leaves those entries
        // allocated instead of freeing them.
        if self.pid != std::process::id() {
            self.cache.forget();
        }
    }
}

#[pymethods]
impl Core {
    #[new]
    fn new(model: &[u8]) -> PyResult<Self> {
        let lang = std::str::from_utf8(model)
            .map_err(|e| e.to_string())
            .and_then(load::language)
            .map_err(PyValueError::new_err)?;
        Ok(Core { lang: Arc::new(lang), pid: std::process::id(), cache: Cache::default() })
    }

    /// Return a new Core that shares this model and starts with an empty cache in the current process.
    ///
    /// G2P calls it on the first use after a fork, so the child never uses the cache or threads of the parent.
    fn fork(&self) -> Core {
        Core { lang: self.lang.clone(), pid: std::process::id(), cache: Cache::default() }
    }

    /// Return a list of cls(start, end, ipa, phones), a tuple subclass, for each word of s that has a reading.
    ///
    /// start and end are character offsets into s, ipa is the phone string and phones the same as a tuple. New words
    /// are read on all cores if there are at least 64 of them. ipa and phones are the reading the word takes before
    /// its next word (context.rs), so a liaison form in French les amis.
    fn read<'py>(&self, py: Python<'py>, s: &str, cls: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
        let new = py.get_type::<PyTuple>().getattr("__new__")?;
        let (tokens, ids, have, alt) = text::resolve(py, &self.cache, &self.lang, s);
        let out = PyList::empty(py);
        let mut made: Vec<Option<(Bound<'py, PyString>, Bound<'py, PyTuple>)>> = vec![None; have.len()];
        let mut alt = alt.into_iter().peekable();
        for (k, (t, &i)) in tokens.iter().zip(&ids).enumerate() {
            let e = &have[i as usize];
            if let Some((_, x)) = alt.next_if(|x| x.0 == k) {
                out.append(new.call1((
                    &cls,
                    (t.char_start, t.char_end, PyString::new(py, x.ipa()), PyTuple::new(py, x.phones())?),
                ))?)?;
            } else if !e.is_empty() {
                if made[i as usize].is_none() {
                    made[i as usize] = Some((PyString::new(py, e.ipa()), PyTuple::new(py, e.phones())?));
                }
                let (ipa, phones) = made[i as usize].as_ref().unwrap();
                out.append(new.call1((&cls, (t.char_start, t.char_end, ipa, phones)))?)?;
            }
        }
        Ok(out)
    }

    /// Return s with each word that has a reading replaced by its phone string in context, as in read. Everything
    /// else stays as it was.
    ///
    /// A text of 1 MiB or more is read in pieces on all cores, cut at blank lines and sentence ends, so the result is
    /// the same as in one piece.
    fn ipa(&self, py: Python<'_>, s: &str) -> String {
        py.detach(|| text::ipa(&self.cache, &self.lang, s).concat())
    }
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Core>()
}
