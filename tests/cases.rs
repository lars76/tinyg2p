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
    for row in rows("cases.tsv") {
        // The table writes a line break in a text as \n or \r.
        let [lang, text, want] = [0, 1, 2].map(|i| row[i].replace("\\r", "\r").replace("\\n", "\n"));
        let got = g.get(&lang).ipa(&text);
        if got != want {
            wrong.push(format!("{lang} {text:?}: {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A text of 1 MiB or more is read in pieces cut at blank lines (text/mod.rs cuts) and reads as the whole text. DI is
/// spelled, although CAPO stands before it across a blank line.
#[test]
fn big_text_reads_as_its_pieces() {
    let g = Reader::language("it-IT").unwrap();
    let unit = "la casa CAPO\n\nDI qualcosa ";
    let n = (1 << 20) / unit.len() + 2;
    assert_eq!(g.ipa(&unit.repeat(n)), g.ipa(unit).repeat(n));
}

/// The same with an HTML comment that holds a blank line: no cut falls into it, so its words stay as written.
#[test]
fn big_text_keeps_its_comments() {
    let g = Reader::language("en-US").unwrap();
    let unit = "<!-- old text\n\nThe man reads it. -->\nHello world.\n";
    assert!(g.ipa(unit).starts_with("<!-- old text\n\nThe man reads it. -->"));
    let n = (1 << 20) / unit.len() + 2;
    assert_eq!(g.ipa(&unit.repeat(n)), g.ipa(unit).repeat(n));
}

/// The same for a heteronym: a blank line is an edge of the text for it. Without one the words before change the
/// reading.
#[test]
fn heteronyms_read_as_in_pieces() {
    let g = Reader::language("en-US").unwrap();
    for (before, after) in [("They", "Record sales."), ("He had", "Read this."), ("They have no", "Use it.")] {
        assert!(!g.ipa(&format!("{before} {after}")).ends_with(&g.ipa(after)), "{before} {after}");
        let unit = format!("{before}\n\n{after}\n\n");
        assert!(g.ipa(&unit).ends_with(&g.ipa(&format!("{after}\n\n"))), "{unit}");
    }
    // Mostly lines without words: the heteronyms are slow without optimization, and other tests measure time meanwhile.
    let unit = format!("They\n\nRecord sales.\n\n{}", "----------\n\n".repeat(400));
    let n = (1 << 20) / unit.len() + 2;
    assert_eq!(g.ipa(&unit.repeat(n)), g.ipa(&unit).repeat(n));
}

/// A numbered list after a sentence, 1.4 MiB: the line break after must. is no cut, since blessed after the list number
/// does not read as at the start of a sentence.
#[test]
fn big_text_with_a_list_reads_as_its_lines() {
    let g = Reader::language("en-US").unwrap();
    let unit = "He must.\n2. blessed are the poor.\n";
    assert_eq!(g.ipa(unit), "hi ˈməst.\nˈtuː. ˈblɛst əɹ ðə ˈpʊɹ.\n");
    assert_eq!(g.ipa(&unit.repeat(60_000)), g.ipa(unit).repeat(60_000));
}

/// Text typed in NFD (A and U+0308 for Ä) reads as the same text in NFC, and the spans of read hold the text of the
/// caller. Text that stays as written stays in NFD, so both are compared in NFC.
#[test]
fn decomposed_text_reads_as_composed() {
    use unicode_normalization::UnicodeNormalization;
    let nfc = |s: &str| s.nfc().collect::<String>();
    let same = |r: &Reader, text: &str| {
        let nfd: String = text.nfd().collect();
        assert_ne!(nfd, text);
        assert_eq!(nfc(&r.ipa(&nfd)), nfc(&r.ipa(text)), "{text}");
        let words = |s: &str| -> Vec<(String, String)> {
            r.read(s, 1).unwrap().iter().map(|w| (nfc(&s[w.start..w.end]), w.reading.ipa().to_string())).collect()
        };
        assert_eq!(words(&nfd), words(text), "{text}");
    };
    let mut g = Readers(HashMap::new());
    assert_eq!(g.get("de-DE").ipa("Bücher o. A\u{308}. sind"), "ˈbyːçɐ oːdɐˈɛːnlɪçəs zɪnt");
    for (lang, text) in [
        ("de-DE", "#MärzRevolution"),
        ("de-DE", "DIE BÜRGER UND DIE MÜLLER"),
        ("fr-FR", "les invité(e)s"),
        ("fr-FR", "les élu(é)s"),
        ("de-DE", "die Jüd*innen"),
        ("fr-FR", "jusqu´où"),
        ("en-US", "mail rené@example.com today"),
        ("de-DE", "é2 dl und"),
        ("fr-FR", "LES DÉPUTÉ·E·S SONT À PARIS"),
        ("de-DE", "Ü.DI"),
        ("fr-FR", "m/é/d"),
        ("es-ES", "/hü"),
        ("fr-FR", "2-É.p"),
    ] {
        same(g.get(lang), text);
    }
    let ja = Reader::language("ja-JP").unwrap();
    for text in ["ぱ\u{3099}", "が\u{3099}", "がっこうのぱん", "学校（がっこう）へ"] {
        same(&ja, text);
    }
}

/// Reads text(8 n) once in less than 3 times the time of eight reads of text(n), each with an empty cache. Linear time
/// gives 1 and quadratic time 8. Both sides take equally long, so a busy computer slows them alike, and only the fastest
/// of up to 20 tries counts.
fn reads_in_linear_time(r: &Reader, n: usize, text: impl Fn(usize) -> String) {
    let sides = [(text(n), 8), (text(8 * n), 1)];
    let mut fastest = [f64::INFINITY; 2];
    for _ in 0..20 {
        for ((s, times), best) in sides.iter().zip(&mut fastest) {
            let readers: Vec<Reader> = (0..*times).map(|_| r.fork()).collect();
            let t = std::time::Instant::now();
            for r in &readers {
                r.ipa(s);
                r.read(s, 1).unwrap();
            }
            *best = best.min(t.elapsed().as_secs_f64());
        }
        if fastest[1] < 3.0 * fastest[0] {
            return;
        }
    }
    panic!("{:?}...: {fastest:?} s", sides[0].0.chars().take(20).collect::<String>());
}

/// Markup, dashes, references, brackets, dotted capitals, and a long stretch that NFC changes, with no character that
/// starts a new stretch (text/mod.rs nfc_start).
#[test]
fn long_texts_read_in_linear_time() {
    let readers = ["en-US", "zh-CN", "ja-JP"].map(|l| Reader::language(l).unwrap());
    for piece in [
        "<b>",
        "<!-- ",
        "<a b=",
        "word<i>",
        "&amp;",
        "1-",
        "5 <br> ",
        "\"(",
        "read \"",
        "a\n\n\n\n\n",
        "A.B.",
        "東京（で",
        "東京（ほげ）で",
        "www.a中www.a中www.a中www.a中www.a中",
        "\u{212a}\u{2000}",
        "\u{f900}\u{f901}\u{f902}\u{f903}",
    ] {
        for r in &readers {
            reads_in_linear_time(r, 500, |n| piece.repeat(n));
        }
    }
    reads_in_linear_time(&readers[1], 5_000, |n| format!("你{}", "\u{200b}".repeat(n)));
    // Letters that touch a number, more than a word holds.
    reads_in_linear_time(&readers[0], 500, |n| format!("{}2024", "Ab".repeat(n)));
    // Distinct text of one run, whose units and labels are no repeats.
    let pool: Vec<char> = "很我你好小老总有也想走买米水马".chars().collect();
    let mut x: u64 = 88172645463325252;
    let text: String = std::iter::repeat_with(|| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        pool[x as usize % pool.len()]
    })
    .take(20_000)
    .collect();
    reads_in_linear_time(&readers[1], 2_500, |n| text.chars().take(n).collect());
}

/// Where NFC moves a mark across the edge of a word of a run model, each byte of the caller's text is in exactly one
/// span of read or between them, and read rebuilds ipa. A Latin letter before a voicing mark is a foreign word with its
/// marks, in NFC. A zero-width character inside a run is in the span of the unit before it, also where a long run is
/// cut.
#[test]
fn every_byte_of_the_text_is_given_once() {
    let (ja, zh) = (Reader::language("ja-JP").unwrap(), Reader::language("zh-CN").unwrap());
    let given_once = |r: &Reader, s: &str| {
        let (mut rebuilt, mut at, words) = (String::new(), 0, r.read(s, 3).unwrap());
        for w in &words {
            assert!(at <= w.start && w.start <= w.end && w.end <= s.len(), "{s:?}: {}-{} after {at}", w.start, w.end);
            rebuilt.push_str(&s[at..w.start]);
            rebuilt.push_str(w.reading.ipa());
            at = w.end;
        }
        rebuilt.push_str(&s[at..]);
        let ipa = r.ipa(s);
        assert_eq!(rebuilt.replace(' ', ""), ipa.replace(' ', ""), "{s:?}");
        (ipa, words.iter().map(|w| (w.start, w.end)).collect::<Vec<_>>())
    };
    for (s, want) in [
        ("A\u{3099}\u{30a}", "\u{c5}\u{3099}"),
        ("n\u{3099}\u{323}", "\u{1e47}\u{3099}"),
        ("x\u{302}\u{3099}", "x\u{3099}\u{302}"),
    ] {
        assert_eq!((ja.ipa(s), ja.read(s, 3).unwrap().len()), (want.to_string(), 0), "{s:?}");
    }
    for (s, want, spans) in [("か\u{301}\u{3099}", "ɡa", vec![(0, 8)]), ("先生\u{200b}方", "seɴseːɡata", vec![(0, 12)])]
    {
        assert_eq!(given_once(&ja, s), (want.to_string(), spans), "{s:?}");
    }
    let long: Vec<&str> = (0..300).map(|i| ["我", "们", "得", "去"][i % 4]).collect();
    let (_, spans) = given_once(&zh, &long.join("\u{200b}"));
    assert!(spans.windows(2).all(|x| x[0].1 == x[1].0), "{spans:?}");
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

/// The en-US model with a setting of its spelling section changed, or as it is.
fn english(change: Option<(&str, serde_json::Value)>) -> Reader {
    changed(|v| {
        if let Some((key, value)) = change {
            assert_ne!(v["spelling"][key], value);
            v["spelling"][key] = value;
        }
    })
    .unwrap()
}

/// The unpacked model file of lang.
fn unpacked(lang: &str) -> Vec<u8> {
    use std::io::Read;
    let gz = std::fs::read(format!("{}/tinyg2p/models/{lang}.model.gz", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut model = vec![];
    flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut model).unwrap();
    model
}

/// The en-US model with its JSON changed. The text of a model file ends at a zero byte if binary sections follow.
fn changed(change: impl FnOnce(&mut serde_json::Value)) -> Result<Reader, String> {
    let mut model = unpacked("en-US");
    let binary = model.split_off(model.iter().position(|&b| b == 0).unwrap_or(model.len()));
    let mut v: serde_json::Value = serde_json::from_slice(&model).unwrap();
    change(&mut v);
    Reader::new(&[serde_json::to_vec(&v).unwrap(), binary].concat()).map_err(|e| e.to_string())
}

/// A heteronyms section whose templates, features or weights do not fit together is an error, not a panic at the first
/// such word.
#[test]
fn malformed_heteronyms_are_errors() {
    use serde_json::json;
    for (key, value, why) in [
        ("templates", json!([["A", [["word", 129, 0]], 1]]), "beyond"),
        ("templates", json!([["A", [["word", i32::MIN, 0]], 1]]), "beyond"),
        ("templates", json!([["A", [["word", 1, 0]], u32::MAX]]), "beyond"),
        ("templates", json!([["A", [["word", 0, 0]], 1]]), "a template at offset 0"),
        ("text", json!(""), "a header"),
        ("text", json!("#\t- -\t0\t0.1\t0\n#record\t0\t\t0.1\t0"), "a header"),
        ("text", json!("#the\t-\t\t0.1\t0"), "a header"),
        ("text", json!("#\t-\t\t0.1\t0\n#record\t0\t\t0.2\t0"), "a header"),
        ("text", json!("#\t-\t\t1e308\t0"), "line"),
        ("text", json!("#\t-\t\t0.1\t0\n#record\t4\t\t0.1\t0"), "line"),
        ("text", json!("#\t-\t\t0.1\t0\nB1"), "weights left over"),
        ("text", json!("#\t-\t\t0.1\t0"), "weights left over"),
    ] {
        let e = changed(|v| v["heteronyms"][key] = value.clone()).unwrap_err();
        assert!(e.contains(why), "{key} {value}: {e}");
    }
    let more = |v: &mut serde_json::Value| v["heteronyms"]["words"]["zzz"] = json!(["z", "s"]);
    assert!(changed(more).unwrap_err().contains("no header of zzz"));
}

/// The probabilities of a heteronym are those of its model: they sum to 1 and the likeliest reading comes first.
#[test]
fn heteronyms_have_probabilities() {
    let g = Reader::language("en-US").unwrap();
    for (text, at, want) in [("They want to record it.", 3, "ɹɪˈkɔɹd"), ("This is a record.", 3, "ˈɹɛkəɹd")] {
        let w = &g.read(text, 3).unwrap()[at];
        assert_eq!(w.reading.ipa(), want, "{text}");
        let all: Vec<f64> = std::iter::once(&w.reading).chain(&w.alternatives).map(|r| r.p).collect();
        assert!(all.len() > 1 && all[0] > 0.9 && all[0] < 1.0, "{text} {all:?}");
        assert!((all.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{text} {all:?}");
    }
}

/// p means the same however a word is written, and hardly depends on k.
#[test]
fn p_is_how_likely_the_reading_is_right() {
    let mut g = Readers(HashMap::new());
    let mut p = |lang: &str, s: &str, at: usize, k: usize| g.get(lang).read(s, k).unwrap()[at].reading.p;
    // A guessed part keeps its p beside letter names, digits and in the text of another script.
    assert_eq!(p("ko-KR", "LG에서", 0, 1), p("ko-KR", "엘지에서", 0, 1));
    assert!(p("en-US", "Grzybowski", 0, 1) < 0.9);
    assert_eq!(p("zh-CN", "我叫Grzybowski", 2, 1), p("en-US", "Grzybowski", 0, 1));
    assert!(p("en-US", "3D-Grzybowski", 0, 1) < 1.0);
    // A heteronym too.
    assert_eq!(p("zh-CN", "我说bow", 2, 1), p("en-US", "bow", 0, 1));
    // The CRF gives a known word less than 0.999.
    assert_eq!(p("de-DE", "Genie", 0, 1), 0.999);
    // Nothing is guessed in a number, in letter names and in an ending written apart.
    for (lang, s, at) in [("en-US", "$3.50", 0), ("en-US", "USA", 0), ("en-US", "Bush 's", 1), ("zh-CN", "3.5", 0)] {
        assert_eq!(p(lang, s, at, 3), 1.0, "{s}");
    }
    for (lang, s) in [("fr-FR", "dix enfants"), ("zh-CN", "行"), ("en-US", "Klein"), ("ja-JP", "行")] {
        assert!((p(lang, s, 0, 1) - p(lang, s, 0, 5)).abs() < 0.02, "{s}");
    }
}

/// A word without a vowel that holds a symbol letter of the model reads empty and prints as written (hmm). Without
/// symbol letters it is spelled like Pd.
#[test]
fn symbol_letters_are_data() {
    assert_eq!(english(None).ipa("hmm"), "hmm");
    assert_eq!(english(Some(("symbol_letters", serde_json::json!([])))).ipa("hmm"), "eɪtʃɛmˈɛm");
}

/// A word of one letter repeated is spelled up to spelled_repeats letters (www), a longer one reads as an ordinary
/// word, its letter once (zzzz as z). With a higher limit zzzz is spelled.
#[test]
fn spelled_repeats_are_data() {
    assert_eq!(english(None).ipa("www zzzz"), "dəbəljuːdəbəljuːˈdəbəljuː ˈziː");
    let four = english(Some(("spelled_repeats", serde_json::json!(4))));
    assert_eq!(four.ipa("www zzzz zzzzz"), "dəbəljuːdəbəljuːˈdəbəljuː ziːziːziːˈziː ˈziː");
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

/// What ipa writes between two words that touch, and between a word and a letter next to it: the gap of a run model
/// (zh-CN, yue-HK, ja-JP), else nothing.
fn gap(lang: &str) -> String {
    let head: serde_json::Value = serde_json::from_slice(unpacked(lang).split(|&b| b == 0).next().unwrap()).unwrap();
    head["runs"]["gap"].as_str().unwrap_or_default().to_string()
}

#[test]
fn read_agrees_with_ipa() {
    let (mut g, mut gaps) = (Readers(HashMap::new()), HashMap::new());
    for row in rows("cases.tsv") {
        let (lang, text) = (&row[0], &row[1].replace("\\r", "\r").replace("\\n", "\n"));
        let between: &String = gaps.entry(lang.clone()).or_insert_with(|| gap(lang));
        let r = g.get(lang);
        let (mut out, mut at) = (String::new(), 0);
        let words = r.read(text, 3).unwrap();
        // The text between two words, or the gap where two words or a word and a letter touch.
        let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        for (i, w) in words.iter().enumerate() {
            let mid = &text[at..w.start];
            if i > 0 && (mid.is_empty() || letter(mid.chars().next())) {
                out += between;
            }
            out += mid;
            if letter(mid.chars().next_back()) {
                out += between;
            }
            out += w.reading.ipa();
            at = w.end;
            assert_eq!(w.reading.phones().concat(), w.reading.ipa(), "{lang} {text}");
            let sum = w.reading.p + w.alternatives.iter().map(|a| a.p).sum::<f64>();
            assert!(w.reading.p > 0.0 && w.reading.p <= 1.0 && sum <= 1.0 + 1e-9 && w.alternatives.len() <= 2);
        }
        if !words.is_empty() && letter(text[at..].chars().next()) {
            out += between;
        }
        assert_eq!(out + &text[at..], r.ipa(text), "{lang} {text}");
    }
}
