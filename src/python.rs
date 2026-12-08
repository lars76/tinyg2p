//! The Python extension tinyg2p._core. It holds one class, Core, a Reader that Python can call.

use crate::{MAX_K, Reader, Reading};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyList, PyString, PyTuple};
use rustc_hash::FxHashMap;

/// A Reader for Python, with the id of the process it was made in.
#[pyclass(frozen, module = "tinyg2p._core")]
struct Core {
    reader: Reader,
    pid: u32,
}

/// Every error of the reader is a ValueError with the same message.
impl From<crate::Error> for PyErr {
    fn from(e: crate::Error) -> PyErr {
        PyValueError::new_err(e.to_string())
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // A Core dropped in a forked child holds the cache the parent filled. Reader::forget leaves those entries
        // allocated instead of freeing them.
        if self.pid != std::process::id() {
            self.reader.forget();
        }
    }
}

#[pymethods]
impl Core {
    #[new]
    fn new(model: &[u8]) -> PyResult<Self> {
        Ok(Core { reader: Reader::new(model)?, pid: std::process::id() })
    }

    /// A Core on the same model with an empty cache, for the first use after a fork.
    fn fork(&self) -> Core {
        Core { reader: self.reader.fork(), pid: std::process::id() }
    }

    /// Reader::read as a list of cls(start, end, ipa, phones, p, alternatives), start and end in characters.
    #[pyo3(signature = (s, cls, k = 1.0))]
    fn read<'py>(&self, py: Python<'py>, s: &str, cls: Bound<'py, PyAny>, k: f64) -> PyResult<Bound<'py, PyList>> {
        let new = py.get_type::<PyTuple>().getattr("__new__")?;
        let words = py.detach(|| self.reader.read_number(s, k))?;
        let out = PyList::empty(py);
        // The objects of a reading are made once, as the cached readings of a repeated word share one allocation. The
        // address of its ipa string is the start of that allocation.
        let mut made: FxHashMap<*const u8, (Bound<'py, PyString>, Bound<'py, PyTuple>)> = FxHashMap::default();
        let mut object = |r: &Reading| -> PyResult<(Bound<'py, PyString>, Bound<'py, PyTuple>)> {
            if let Some(x) = made.get(&r.ipa().as_ptr()) {
                return Ok(x.clone());
            }
            let x = (PyString::new(py, r.ipa()), PyTuple::new(py, r.phones())?);
            made.insert(r.ipa().as_ptr(), x.clone());
            Ok(x)
        };
        let none = PyTuple::empty(py);
        // Byte offsets to character offsets, counted on from the previous offset as the words come in order.
        let (mut byte, mut chars) = (0, 0);
        let mut at = |b: usize| {
            chars += s[byte..b].chars().count();
            byte = b;
            chars
        };
        for w in &words {
            let span = (at(w.start), at(w.end));
            let mut alternatives = vec![];
            for r in &w.alternatives {
                let (ipa, phones) = object(r)?;
                alternatives.push(new.call1((&cls, (span.0, span.1, ipa, phones, r.p, &none)))?);
            }
            let (ipa, phones) = object(&w.reading)?;
            let p = w.reading.p;
            out.append(new.call1((&cls, (span.0, span.1, ipa, phones, p, PyTuple::new(py, alternatives)?)))?)?;
        }
        Ok(out)
    }

    /// Reader::ipa.
    fn ipa(&self, py: Python<'_>, s: &str) -> String {
        py.detach(|| self.reader.ipa(s))
    }
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("MAX_K", MAX_K)?;
    m.add_class::<Core>()
}
