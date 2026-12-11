//! The cases the Python and npm tests read (tests/*.tsv), through the Rust Reader. Run with --features models.
#![cfg(feature = "models")]

use std::collections::HashMap;
use tinyg2p::Reader;

/// The rows of tests/name, split at tabs, without blank lines and # comments.
fn rows(name: &str) -> Vec<Vec<String>> {
    let path = format!("{}/tests/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines()
        .filter(|r| !r.is_empty() && !r.starts_with('#'))
        .map(|r| r.split('\t').map(String::from).collect())
        .collect()
}

/// One reader per language, made on first use.
struct Readers(HashMap<String, Reader>);

impl Readers {
    fn get(&mut self, lang: &str) -> &Reader {
        self.0.entry(lang.to_string()).or_insert_with(|| Reader::language(lang).unwrap())
    }
}

#[test]
fn ipa_gives_the_cases() {
    let mut g = Readers(HashMap::new());
    let mut wrong = vec![];
    for name in ["cases.tsv", "context_cases.tsv"] {
        for row in rows(name) {
            // cases.tsv writes a line break in a text as \n or \r.
            let [lang, text, want] = [0, 1, 2].map(|i| row[i].replace("\\r", "\r").replace("\\n", "\n"));
            let got = g.get(&lang).ipa(&text);
            if got != want {
                wrong.push(format!("{name} {lang} {text:?}: {got:?}, want {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn read_gives_the_read_cases() {
    let mut g = Readers(HashMap::new());
    for row in rows("read_cases.tsv") {
        let (lang, text, k, want) = (&row[0], &row[1], row[2].parse().unwrap(), &row[3]);
        let words = g.get(lang).read(text, k).unwrap();
        let w = &words[0];
        let got: Vec<&str> = std::iter::once(&w.reading).chain(&w.alternatives).map(|r| r.ipa()).collect();
        assert_eq!(got.join(" "), *want, "{lang} {text}");
        assert_eq!(w.reading.p == 1.0, w.alternatives.is_empty(), "{lang} {text}");
    }
}

#[test]
fn read_rejects_k_out_of_range() {
    let g = Reader::language("de-DE").unwrap();
    for k in [0, tinyg2p::MAX_K + 1] {
        let e = g.read("Haus", k).unwrap_err().to_string();
        assert_eq!(e, format!("k must be an integer from 1 to {}", tinyg2p::MAX_K));
    }
    assert!(g.read("Haus", tinyg2p::MAX_K).is_ok());
}

#[test]
fn unknown_language_unwraps_with_a_message() {
    // unwrap_err needs Reader: Debug.
    let e = Reader::language("xx").unwrap_err().to_string();
    assert!(e.starts_with("unknown language \"xx\""), "{e}");
}

#[test]
fn read_agrees_with_ipa() {
    let mut g = Readers(HashMap::new());
    for row in rows("context_cases.tsv").into_iter().chain(rows("cases.tsv")) {
        let (lang, text) = (&row[0], &row[1].replace("\\r", "\r").replace("\\n", "\n"));
        let r = g.get(lang);
        let (mut out, mut at) = (String::new(), 0);
        for w in r.read(text, 3).unwrap() {
            out += &text[at..w.start];
            out += w.reading.ipa();
            at = w.end;
            assert_eq!(w.reading.phones().concat(), w.reading.ipa(), "{lang} {text}");
            let sum = w.reading.p + w.alternatives.iter().map(|a| a.p).sum::<f64>();
            assert!(w.reading.p > 0.0 && w.reading.p <= 1.0 && sum <= 1.0 + 1e-9 && w.alternatives.len() <= 2);
        }
        assert_eq!(out + &text[at..], r.ipa(text), "{lang} {text}");
    }
}
