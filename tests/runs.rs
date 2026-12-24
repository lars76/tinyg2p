//! Run models: small hand-built models of the symbol codec (zh-like) and the text codec (ja-like), then the shipped
//! zh-CN, ja-JP and yue-HK models (with --features models).

use serde_json::{Value, json};
use tinyg2p::Reader;

/// The spelling section of a model without letters.
fn spelling() -> Value {
    json!({"vowel_letters": [], "hiatus": [], "onset_letters": [""], "closing_letters": [], "lengthening_letters": [],
           "final_consonant_open": false, "stress_final_consonant_open": false, "classes": {}, "stress": "none",
           "vowel_phones": [], "form": "nfc", "apostrophe": false, "symbol_letters": [], "spelled_repeats": 3})
}

fn varint(mut n: u64, out: &mut Vec<u8>) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// The edge kind table of kind (model/classes.rs EdgesFile): ranges of code points with one kind.
fn edge_table(kind: impl Fn(char) -> u64) -> Vec<u8> {
    let mut ranges: Vec<(u64, u64)> = vec![];
    for o in 0..0x110000u32 {
        let k = char::from_u32(o).map_or(2, &kind);
        match ranges.last_mut() {
            Some(r) if r.1 == k => r.0 += 1,
            _ => ranges.push((1, k)),
        }
    }
    let mut out = vec![];
    varint(ranges.len() as u64, &mut out);
    for (n, k) in ranges {
        varint(n, &mut out);
        varint(k, &mut out);
    }
    out
}

/// The kinds of the hand-built models. U+001C is a digit, so the table decides, not a Unicode property.
fn kind(c: char) -> u64 {
    match c {
        '0'..='9' | '\u{1c}' => 0,
        'a'..='z' | 'A'..='Z' => 1,
        _ => 2,
    }
}

/// The bytes of a model file: the JSON text of v with "binary" listing sections, a NUL, then the sections.
fn file(mut v: Value, sections: &[(&str, Vec<u8>)]) -> Vec<u8> {
    v["binary"] = sections.iter().map(|(n, b)| json!([n, b.len()])).collect();
    let mut out = serde_json::to_vec(&v).unwrap();
    out.push(0);
    sections.iter().for_each(|(_, b)| out.extend(b));
    out
}

/// The character table (runs.rs CodecFile chars) of (character, stored cost, stored default, stored class) rows in
/// code point order.
fn chars(rows: &[(char, u64, u64, u64)]) -> Vec<u8> {
    let mut out = vec![];
    varint(rows.len() as u64, &mut out);
    let mut prev = 0;
    for r in rows {
        varint(r.0 as u64 - prev, &mut out);
        prev = r.0 as u64;
    }
    for col in 1..4 {
        rows.iter().for_each(|r| varint([0, r.1, r.2, r.3][col], &mut out));
    }
    out
}

/// The rows text (runs.rs RunsFile rows) of rows "unit TAB cost TAB rest". A cost of 1 is row_cost and left empty.
fn packed(rows: &str) -> String {
    let (mut units, mut costs, mut rests, mut prev) = (vec![], vec![], vec![], String::new());
    for line in rows.split('\n') {
        let mut cols = line.splitn(3, '\t');
        let (u, c) = (cols.next().unwrap(), cols.next().unwrap());
        let keep = prev.chars().zip(u.chars()).take_while(|(a, b)| a == b).count();
        let head = char::from_u32(0x30 + keep as u32).unwrap();
        units.push(format!("{head}{}", u.chars().skip(keep).collect::<String>()));
        costs.push(if c == "1" { "" } else { c });
        rests.push(cols.next().unwrap_or(""));
        prev = u.to_string();
    }
    [units.join("\n"), costs.join("\n"), rests.join("\n")].join("\n")
}

/// The characters of the symbol model: cost 5 (stored 6) and the default symbol (its place in char_symbols).
const CHARS: [(char, u64, u64, u64); 9] = [
    ('不', 6, 1, 0),
    ('你', 6, 2, 0),
    ('儿', 6, 3, 0),
    ('大', 6, 4, 0),
    ('好', 6, 5, 0),
    ('是', 6, 6, 0),
    ('点', 6, 7, 0),
    ('豈', 6, 8, 0),
    ('长', 6, 9, 3),
];

/// The weights of the symbol model's blocks in file order: -20 (A<LATIN of 长), -8 (B>END of 长), 1 (A>DIGIT of 好),
/// 1 (A4 of 不), -1 (A<START of the unit 长大).
const WEIGHTS: [u8; 5] = [236, 248, 1, 1, 255];

/// A zh-like model of the symbol codec with one block each for 长, 好 before a digit, 不 before tone 4, the unit 长大 and
/// the 3-3 feet.
fn symbol_model() -> Value {
    json!({
        "classes": {
            "roles": {"run": [["㐀", "鿿"]]},
            "edges": {"names": ["DIGIT", "LATIN", "OTHER"], "text": ["START", "END"], "table": "@edges"}
        },
        "runs": {
            "unknown": 10.0,
            "gap": " ",
            "cost_scale": 1.0,
            "codec": {"kind": "symbols", "chars": "@chars",
                      "char_symbols": "bu4 ni3 er2 da4 hao3 shi4 dian3 qi3 chang2", "join": "r", "neutral": "5"},
            "rows": packed("你好\t1\t\n点儿\t1\t. r\n长大\t1\t|zhang3 ."),
            "row_cost": 1,
            "blocks": [
                {"target": "char", "decision": "softmax", "templates": [["A", [["char", -1, 0]], 1], ["B", [["char", 1, 0]], 1]],
                 "text": "#长\tchang2 zhang3\t1.0\t0.1\t0.6\nA<LATIN\nB>END"},
                {"decision": "softmax", "templates": [["A", [["char", 1, 0]], 1]], "text": "#好\t- hao1\t0\t1\t0\nA>DIGIT"},
                {"decision": "softmax", "templates": [["A", [["stone", 1, 0]], 1]], "text": "#不\t- bu2\t0\t1\t0\nA4"},
                {"target": "unit", "decision": "softmax", "templates": [["A", [["char", -1, 0]], 1]],
                 "text": "#长大\t0 1\t1\t1\t0\nA<START"},
                {"decision": "feet", "feet": {"where": ["3", "3"], "to": "2", "pair": "", "number": ""}}
            ],
            "weights": "@weights",
            "ipa": {"table": "ni\t\tn i\nhao\t\tx aʊ\nbu\t\tp u\nshi\t\tʂ ɨ\ndian\t\tt j ɛ n\ndianr\t\tt j ɐ˞\n\
                              er\t\tɚ\nchang\t\tʈʂʰ a ŋ\nzhang\t\tʈʂ a ŋ\nda\t\tt a\nqi\t\ttɕʰ i\n\
                              1\t\t˥\n2\t\t˧˥\n3\t\t˨˩˦\n4\t\t˥˩"}
        }
    })
}

/// The symbol model after change, with the weights w, loaded.
fn symbol_with(change: impl FnOnce(&mut Value), w: &[u8]) -> Result<Reader, String> {
    let mut v = symbol_model();
    change(&mut v);
    let s = [("edges", edge_table(kind)), ("chars", chars(&CHARS)), ("weights", w.to_vec())];
    Reader::new(&file(v, &s)).map_err(|e| e.to_string())
}

fn symbols() -> Reader {
    symbol_with(|_| {}, &WEIGHTS).unwrap()
}

/// The rows of the text model.
const TEXT_ROWS: &str =
    "東京\t1\tトーキョー\nの\t0.5\t=\n学校\t1\tガッコー\n日\t2\tヒ|ニチ\n家結\t1\t!0v0g\n書く\t1\tカク\t%0";

/// A ja-like model of the text codec: rows, a compound row, a lemma row, a unit decision that reads 日 as ニチ before a
/// digit, the chain path and the IPA table.
fn text_model() -> Value {
    json!({
        "classes": {
            "roles": {"run": [["ぁ", "ゟ"], ["゠", "ヿ"], ["一", "鿿"], ["々", "々"]]},
            "edges": {"names": ["DIGIT", "LATIN", "OTHER"], "text": ["SE", "SE"], "table": "@edges"},
            "kinds": [["一", "鿿", "K"], ["ぁ", "ゟ", "H"]],
            "other_kind": "T"
        },
        "runs": {
            "unknown": 10.0,
            "gap": " ",
            "cost_scale": 1.0,
            "codec": {
                "kind": "text",
                "fold": [["ぁ", "ゖ", "ァ"], ["ァ", "ヶ", "ァ"], ["ー", "ー", "ー"]],
                "conjugation": "#0\t1\t1\nく\tク\t0\nき\tキ\t0.5",
                "chain": {"chars": [["一", "鿿"], ["々", "々"]],
                          "readings": "結\tケツ::5,5,5|ユイ:k:1,1,1\n家\tカ::5,5,5|イエ:k:4,4,4",
                          "classes": "k", "transitions": [0.0, 0.0, 0.0, 0.0],
                          "maps": {"voice": "カガケゲツヅ", "semi": "ハパ", "geminate": "*ッ"},
                          "edits": [["v", "first", "voice"], ["p", "first", "semi"], ["g", "last", "geminate"]],
                          "repeat": ["々", "voice"], "smoothing": [0.5, 1.0], "candidates": 2}
            },
            "rows": packed(TEXT_ROWS),
            "row_cost": 1,
            "blocks": [
                {"target": "unit", "decision": "softmax", "templates": [["A", [["char", 1, 0]], 1]],
                 "text": "#日\t0 1\t0\t1\t0\nA>DIGIT"},
                {"decision": "chain"}
            ],
            "weights": "@weights",
            "ipa": {"table": "ト\t\tt o\nキョ\t\tkʲ o\nノ\t\tn o\nガ\t\tɡ a\nッ\tコ\tk\nッ\t\tʔ\nコ\t\tk o\nウ\t\tɯ\n\
                              ヒ\t\tç i\nニ\t\tɲ i\nチ\t\ttɕ i\nケ\t\tk e\nツ\t\tts ɯ\nカ\t\tk a\nゲ\t\tɡ e\nク\t\tk ɯ\n\
                              キ\t\tk i\nイ\t\ti\nエ\t\te\nネ\t\tn e\nェ\t\te\nネェ\t\tn eː\nー\t\t+ː\nー\t<ー\t\n\
                              ー\t<ッ\t",
                    "cross": "ェョ"}
        }
    })
}

fn text_with(change: impl FnOnce(&mut Value), w: &[u8]) -> Result<Reader, String> {
    let mut v = text_model();
    change(&mut v);
    Reader::new(&file(v, &[("edges", edge_table(kind)), ("weights", w.to_vec())])).map_err(|e| e.to_string())
}

fn text_reader() -> Reader {
    text_with(|_| {}, &[1]).unwrap()
}

/// s repeated n times, joined by sep.
fn repeat(s: &str, n: usize, sep: &str) -> String {
    vec![s; n].join(sep)
}

/// The symbol codec: rows with the defaults, the merged erhua symbol, and each kind of label.
#[test]
fn symbols_read_units() {
    let z = symbols();
    assert_eq!(z.ipa(""), "");
    // 3-3 inside the unit 你好, and between the units 好 and 你.
    assert_eq!(z.ipa("你好"), "ni˧˥xaʊ˨˩˦");
    assert_eq!(z.ipa("好你"), "xaʊ˧˥ ni˨˩˦");
    // A merged 儿 turns the symbol before it into its merged form.
    assert_eq!(z.ipa("点儿"), "tjɐ˞˨˩˦");
    assert_eq!(z.ipa("儿"), "ɚ˧˥");
    // A merged 儿 that cannot merge reads alone: after a 儿 or after a character without a symbol (㐀).
    let rows = "㐀儿\t1\t. r\n你好\t1\t\n儿儿\t1\t. r\n点儿\t1\t. r\n长大\t1\t|zhang3 .";
    let z3 = symbol_with(|v| v["runs"]["rows"] = json!(packed(rows)), &WEIGHTS).unwrap();
    assert_eq!(z3.ipa("儿儿"), "ɚ˧˥ɚ˧˥");
    assert_eq!(z3.ipa("㐀儿"), "㐀ɚ˧˥");
    // Without codec join no symbol has a merged form, so a merged 儿 reads alone.
    let z2 = symbol_with(|v| v["runs"]["codec"].as_object_mut().unwrap().remove("join").map_or((), |_| ()), &WEIGHTS);
    assert_eq!(z2.unwrap().ipa("点儿"), "tjɛn˨˩˦ɚ˧˥");
    // The label bu2: 不 before a syllable of tone 4.
    assert_eq!(z.ipa("不是"), "pu˧˥ ʂɨ˥˩");
    assert_eq!(z.ipa("不好"), "pu˥˩ xaʊ˨˩˦");
    // The label hao1 on 好 before a digit.
    assert_eq!(z.ipa("好3"), "xaʊ˥ 3");
    assert_eq!(z.ipa("好"), "xaʊ˨˩˦");
}

/// The rows layout: 你好点儿 keeps the two characters of 你好, and an empty cost is row_cost. At cost 3 it is one unit when
/// the other rows cost 5 each, and two units when they cost 1 each.
#[test]
fn rows_are_front_coded_with_a_row_cost() {
    let with = |row_cost: f64| {
        let rows = "0你好\n2点儿\n0点儿\n0长大\n\n3\n\n\n\n\n. r\n|zhang3 .";
        symbol_with(|v| (v["runs"]["rows"], v["runs"]["row_cost"]) = (json!(rows), json!(row_cost)), &WEIGHTS).unwrap()
    };
    assert_eq!(with(5.0).ipa("你好点儿"), "ni˧˥xaʊ˧˥tjɛn˨˩˦ɚ˧˥");
    assert_eq!(with(1.0).ipa("你好点儿"), "ni˧˥xaʊ˧˥ tjɐ˞˨˩˦");
}

/// A symbol codec without symbols reads as a symbol codec: each character without a symbol stays as written.
#[test]
fn symbol_codec_without_symbols() {
    let mut v = symbol_model();
    let runs = &mut v["runs"];
    (runs["codec"]["char_symbols"], runs["ipa"]["table"]) = (json!(""), json!(""));
    (runs["rows"], runs["blocks"]) = (json!(packed("你好\t1\t")), json!([]));
    let s = [("edges", edge_table(kind)), ("chars", chars(&[('你', 6, 0, 0), ('好', 6, 0, 0)])), ("weights", vec![])];
    assert_eq!(Reader::new(&file(v, &s)).unwrap().ipa("你好"), "你好");
}

/// The softmax decision: the label of the highest score if its probability is at least min_p (0.6), else kept.
#[test]
fn softmax_min_p() {
    let z = symbols();
    assert_eq!(z.ipa("长是"), "ʈʂaŋ˨˩˦ ʂɨ˥˩");
    assert_eq!(z.ipa("长"), "ʈʂʰaŋ˧˥");
    assert_eq!(z.ipa("a长是"), "a ʈʂʰaŋ˧˥ ʂɨ˥˩");
}

/// A unit decision picks a reading of its row, after the softmax changed its 长.
#[test]
fn unit_decision_picks_a_row_reading() {
    let z = symbols();
    assert_eq!(z.ipa("长大"), "ʈʂʰaŋ˧˥ta˥˩");
    assert_eq!(z.ipa("a长大"), "a ʈʂaŋ˨˩˦ta˥˩");
}

/// A template over b offsets gives one feature per distinct value, from offset a to the run edge. In
/// block 1 好 reads hao1 when the units after it hold both 不 and 是, and a value seen twice counts once.
#[test]
fn a_template_over_offsets_gives_one_feature_per_value() {
    let block = |tpl: Value, text: &'static str| {
        move |v: &mut Value| v["runs"]["blocks"][1] = json!({"decision": "softmax", "templates": [tpl], "text": text})
    };
    let w = [236, 248, 1, 1, 1, 255];
    let bag =
        |a: i32, b: i32| symbol_with(block(json!(["A", [["unit", a, 0]], b]), "#好\t- hao1\t-1.5\t1\t0\nA不\nA是"), &w);
    let z = bag(1, 8).unwrap();
    assert_eq!(z.ipa("好不是"), "xaʊ˥ pu˧˥ ʂɨ˥˩");
    assert_eq!(z.ipa("好是不"), "xaʊ˥ ʂɨ˥˩ pu˥˩");
    assert_eq!(z.ipa("好是是"), "xaʊ˨˩˦ ʂɨ˥˩ ʂɨ˥˩");
    assert_eq!(z.ipa("不是好"), "pu˧˥ ʂɨ˥˩ xaʊ˨˩˦");
    // At most b units, the run edge, and the other side.
    assert_eq!(bag(1, 1).unwrap().ipa("好不是"), "xaʊ˨˩˦ pu˧˥ ʂɨ˥˩");
    assert!(z.ipa("好不,是").starts_with("xaʊ˨˩˦"));
    assert_eq!(bag(-1, 8).unwrap().ipa("不是好"), "pu˧˥ ʂɨ˥˩ xaʊ˥");
    // Classes: 长 has class 2. A unit without a class gives -.
    let class = block(json!(["A", [["class", 1, 0]], 8]), "#好\t- hao1\t-0.5\t1\t0\nA2");
    let z = symbol_with(class, &WEIGHTS).unwrap();
    assert_eq!(z.ipa("好长"), "xaʊ˥ ʈʂʰaŋ˧˥");
    assert_eq!(z.ipa("好不"), "xaʊ˨˩˦ pu˥˩");
    // Refused: too many offsets, and none.
    let tpls = |t: Value| move |v: &mut Value| v["runs"]["blocks"][1]["templates"] = t;
    let far = json!([["A", [["unit", 1, 0]], 1000]]);
    assert!(symbol_err(tpls(far)).contains("beyond"));
    assert!(symbol_err(tpls(json!([["A", [["unit", 1, 0]], 0]]))).contains("below 0"));
}

/// read gives one word per unit, with the other readings where a block or the shares chose. A foreign word (3a) has no
/// reading, so read leaves it out.
#[test]
fn read_gives_units() {
    let words = symbols().read("你好不是3a长大", 3).unwrap();
    let got: Vec<(usize, usize, &str)> = words.iter().map(|w| (w.start, w.end, w.reading.ipa())).collect();
    let want = [(0, 6, "ni˧˥xaʊ˨˩˦"), (6, 9, "pu˧˥"), (9, 12, "ʂɨ˥˩"), (14, 20, "ʈʂaŋ˨˩˦ta˥˩")];
    assert_eq!(got, want);
    let p: Vec<(f64, usize)> = words.iter().map(|w| (w.reading.p, w.alternatives.len())).collect();
    let block = 1.0 / (1.0 + (-1.0_f64).exp());
    let want = [(0.5, 1), (block, 1), (1.0, 0), (block, 1)];
    assert!(p.iter().zip(want).all(|(x, y)| (x.0 - y.0).abs() < 1e-12 && x.1 == y.1), "{p:?}");
    let words = text_reader().read("東京の学校", 1).unwrap();
    let got: Vec<(usize, usize, &str)> = words.iter().map(|w| (w.start, w.end, w.reading.ipa())).collect();
    assert_eq!(got, [(0, 6, "toːkʲoː"), (6, 9, "no"), (9, 15, "ɡakkoː")]);
}

/// A run over 128 letters is cut into pieces and reads as the uncut run when the cut falls between units.
#[test]
fn long_runs_are_cut() {
    assert_eq!(symbols().ipa(&"你好".repeat(1000)), repeat("ni˧˥xaʊ˨˩˦", 1000, " "));
    assert_eq!(text_reader().ipa(&"の".repeat(1000)), repeat("no", 1000, " "));
    assert_eq!(text_reader().ipa(&"東京".repeat(600)), repeat("toːkʲoː", 600, " "));
    let words = text_reader().read(&"の".repeat(300), 1).unwrap();
    assert_eq!(words.len(), 300);
    assert!(words.windows(2).all(|w| w[0].end == w[1].start));
}

/// A zero-width character inside a run is ignored, also where it is a run letter with a row.
#[test]
fn zero_width_is_no_letter() {
    let rows = "你好\t1\t\n点儿\t1\t. r\n长大\t1\t|zhang3 .\n\u{200b}\t1\t";
    let z = symbol_with(
        |v| {
            v["classes"]["roles"]["run"] = json!([["㐀", "鿿"], ["\u{200b}", "\u{200b}"]]);
            v["runs"]["rows"] = json!(packed(rows));
        },
        &WEIGHTS,
    )
    .unwrap();
    assert_eq!(z.ipa("你\u{200b}好"), "ni˧˥xaʊ˨˩˦");
    assert_eq!(z.ipa("\u{200b}"), "\u{200b}");
}

/// A run is read in the model's normalization form (NFC).
#[test]
fn runs_read_nfc() {
    assert_eq!(text_reader().ipa("か\u{3099}っこう"), text_reader().ipa("がっこう"));
    assert_eq!(symbols().ipa("\u{F900}"), "tɕʰi˨˩˦");
}

/// The map (runs.rs RunsFile map): 妳 reads as its one form 你, a pair key reads as one letter, and 是 with the forms 是长
/// takes the form that a row or the cheapest split needs.
#[test]
fn map_forms() {
    let rows = "你好\t1\t\n点儿\t1\t. r\n长\t1\t\n长大\t1\t|zhang3 .";
    let map = json!({"妳": "你", "大大": "大", "是": "是长"});
    let z = symbol_with(
        |v| {
            v["runs"]["rows"] = json!(packed(rows));
            v["runs"]["map"] = map;
        },
        &WEIGHTS,
    )
    .unwrap();
    assert_eq!(z.ipa("妳好"), z.ipa("你好"));
    assert_eq!(z.ipa("大大"), z.ipa("大"));
    assert_eq!(z.ipa("是"), "ʂɨ˥˩");
    assert_eq!(z.ipa("是大"), z.ipa("长大"));
    assert_eq!(z.ipa("妳是"), z.ipa("你长"));
    let words = z.read("是大大", 1).unwrap();
    let got: Vec<(usize, usize, &str)> = words.iter().map(|w| (w.start, w.end, w.reading.ipa())).collect();
    assert_eq!(got, [(0, 9, "ʈʂʰaŋ˧˥ta˥˩")]);
}

/// The edge kind of the character beyond a run comes from the model's table, not from Unicode properties.
#[test]
fn edge_kinds_come_from_the_model() {
    let z = symbols();
    assert_eq!(z.ipa("好½"), "xaʊ˨˩˦ ½");
    assert_eq!(z.ipa("好Ⓐ"), "xaʊ˨˩˦ Ⓐ");
    assert_eq!(z.ipa("好\u{1c}"), "xaʊ˥\u{1c}");
    let k = text_reader();
    assert_eq!(k.ipa("日3"), "ɲitɕi 3");
    assert_eq!(k.ipa("日a"), "çi a");
    assert_eq!(k.ipa("日"), "çi");
}

/// Letters and digits the model cannot read (㐂, 3a, ABC) are a foreign word: as written, with a gap on each side. Other
/// text beside a run and a run without phones stay as written.
#[test]
fn unknown_characters_stay() {
    let z = symbols();
    assert_eq!(z.ipa("你㐂好"), "ni˨˩˦ 㐂 xaʊ˨˩˦");
    assert_eq!(z.ipa("㐂"), "㐂");
    assert_eq!(z.ipa("你3a"), "ni˨˩˦ 3a");
    assert_eq!(z.ipa("你、好"), "ni˨˩˦、xaʊ˨˩˦");
    let k = text_reader();
    assert_eq!(k.ipa("東京㐂の"), "toːkʲoː 㐂 no");
    assert_eq!(k.ipa("ABCの学校3"), "ABC no ɡakkoː 3");
    assert_eq!(k.ipa("1ー2"), "1 ー 2");
}

/// The text codec: the IPA table matched longest key first over the run, the suffix item of ー across units, the forms
/// of a lemma row, and the compound code of 家結.
#[test]
fn text_codec_reads_the_table() {
    let k = text_reader();
    assert_eq!(k.ipa("東京の学校"), "toːkʲoː no ɡakkoː");
    assert_eq!(k.ipa("がっこう"), "ɡa k ko ɯ");
    assert_eq!(k.ipa("がー"), "ɡaː");
    assert_eq!(k.ipa("がーー"), "ɡaː");
    assert_eq!(k.ipa("ねぇー"), "neː");
    assert_eq!(k.ipa("がっー"), "ɡa ʔ");
    assert_eq!(k.ipa("書く"), "kakɯ");
    assert_eq!(k.ipa("書き"), "kaki");
    assert_eq!(k.ipa("家結"), "ɡakeʔ");
}

/// The chain path reads chain units next to each other, and the repeat mark voices the reading before it. With 家
/// outside the chain ranges, 結 is alone and prints its text.
#[test]
fn chain_path() {
    let k = text_reader();
    assert_eq!(k.ipa("結家"), "ketsɯ ka");
    assert_eq!(k.ipa("結々"), "ketsɯ ɡetsɯ");
    // After a unit of two characters the repeat mark has no reading of one character to take, so it stays.
    assert_eq!(k.ipa("東京々結"), "toːkʲoː 々 ketsɯ");
    let k = text_with(|v| v["runs"]["codec"]["chain"]["chars"] = json!([["結", "結"], ["々", "々"]]), &[1]).unwrap();
    assert_eq!(k.ipa("結家"), "結 家");
}

/// A follower (column <) is a unit only right after a lead (column >): 日家 reads イエ after 東京, not after の or alone.
#[test]
fn followers_come_after_a_lead() {
    let rows = "東京\t1\tトーキョー\t>\nの\t0.5\t=\n学校\t1\tガッコー\n日\t2\tヒ|ニチ\n日家\t0.5\tイエ\t<";
    let k = text_with(|v| v["runs"]["rows"] = json!(packed(rows)), &[1]).unwrap();
    assert_eq!(k.ipa("東京日家"), "toːkʲoː ie");
    assert_eq!(k.ipa("の日家"), "no çi ka");
    assert_eq!(k.ipa("日家"), "çi ka");
    assert_eq!(k.ipa("東京の学校"), "toːkʲoː no ɡakkoː");
}

fn symbol_err(change: impl FnOnce(&mut Value)) -> String {
    symbol_with(change, &WEIGHTS).unwrap_err()
}

fn text_err(change: impl FnOnce(&mut Value)) -> String {
    text_with(change, &[1]).unwrap_err()
}

/// Each malformed runs section gives an error.
#[test]
fn malformed_models_are_errors() {
    let block = |i: usize, key: &'static str, x: Value| move |v: &mut Value| v["runs"]["blocks"][i][key] = x;
    assert!(symbol_err(block(0, "templates", json!([["A", [["nope", 0, 0]], 1]]))).contains("unknown variant"));
    assert!(symbol_err(block(0, "templates", json!([["AB", [["char", 0, 0]], 1]]))).contains("a character"));
    assert!(symbol_err(block(0, "templates", json!([["A", [["char", 0, 0]], 129]]))).contains("template"));
    assert!(symbol_err(block(0, "templates", json!([["A", [["char", -2000000000, 0]], 1]]))).contains("beyond"));
    assert!(symbol_err(block(0, "templates", json!([["A", [["len", 0, -1]], 1]]))).contains("below 0"));
    assert!(symbol_err(|v| v["runs"]["blocks"][4]["feet"]["where"] = json!(["x", "3"])).contains("tone digits"));
    // A softmax block of target char needs symbols.
    let char_block = |v: &mut Value| v["runs"]["blocks"][1] = json!({"target": "char", "decision": "softmax"});
    assert!(text_err(char_block).contains("symbol codec"));
    assert!(symbol_err(block(1, "text", json!("#好\t- nope\t0\t1\t0\nA>DIGIT"))).contains("block line"));
    assert!(symbol_err(block(1, "text", json!("#好\t- hao1\t0\t1\nA>DIGIT"))).contains("block line"));
    assert!(symbol_err(block(1, "text", json!("A>DIGIT"))).contains("block line"));
    // One bias less than labels.
    assert!(symbol_err(block(1, "text", json!("#好\t- hao1\t\t1\t0"))).contains("block line"));
    assert!(symbol_err(block(1, "text", json!("#好\t- hao1\t0 0\t1\t0"))).contains("block line"));
    assert!(symbol_err(block(3, "text", json!("#长大\t0 2\t1\t1\t0\nA<START"))).contains("block line"));
    assert!(symbol_err(block(1, "target", json!("word"))).contains("unknown variant"));
    assert!(symbol_err(block(1, "decision", json!("vote"))).contains("unknown variant"));
    // A chain block needs no templates or headers and a chain path, target unit needs decision softmax.
    assert!(symbol_err(block(1, "decision", json!("chain"))).contains("chain block"));
    assert!(text_err(block(1, "target", json!("unit"))).contains("target unit"));
    assert!(text_err(block(1, "text", json!("#*\t- r\t0"))).contains("chain block"));
    // A feet block: tone digits, no templates, the only one, and feet only with decision feet.
    let feet = |to: &'static str| {
        move |v: &mut Value| {
            v["runs"]["blocks"][4] =
                json!({"decision": "feet", "feet": {"where": ["3", "3"], "to": to, "pair": "", "number": ""}});
        }
    };
    assert!(symbol_err(feet("x")).contains("tone digit"));
    assert!(
        symbol_err(|v| {
            feet("2")(v);
            v["runs"]["blocks"][4]["templates"] = json!([["A", [["char", 1, 0]], 1]]);
        })
        .contains("feet block")
    );
    assert!(
        symbol_err(|v| {
            feet("2")(v);
            v["runs"]["blocks"][3] = v["runs"]["blocks"][4].clone();
        })
        .contains("is alone")
    );
    let rule = json!({"where": ["3", "3"], "to": "2", "pair": "", "number": ""});
    assert!(symbol_err(block(1, "feet", rule)).contains("feet"));
    assert!(symbol_err(block(2, "text", json!("#不\t- bu2\t0\t1\t0\nA4\nA4"))).contains("twice"));
    assert!(symbol_with(|_| {}, &WEIGHTS[..4]).unwrap_err().contains("truncated"));
    assert!(symbol_with(|_| {}, &[WEIGHTS.as_slice(), &[0]].concat()).unwrap_err().contains("more weights"));
    let rows = |x: &'static str| move |v: &mut Value| v["runs"]["rows"] = json!(packed(x));
    assert!(symbol_err(rows("你好\t1\t.")).contains("model row"));
    assert!(symbol_err(rows("你好\t1\t. nope")).contains("model row"));
    assert!(symbol_err(rows("你好\tinf\t")).contains("model row"));
    assert!(symbol_err(rows("你好\t1\t\tk65535")).contains("model row"));
    assert!(symbol_err(rows("你好\t1\t\t~3")).contains("model row"));
    assert!(symbol_err(rows("你好\t1\t\n你好\t2\t")).contains("twice"));
    // The rows layout: three columns of one length, a kept prefix within the unit before, costs that are numbers.
    let raw = |x: &'static str| move |v: &mut Value| v["runs"]["rows"] = json!(x);
    assert!(symbol_err(raw("0你好\n")).contains("three columns"));
    assert!(symbol_err(raw("0你好\n1\n\n\n")).contains("three columns"));
    assert!(symbol_err(raw("\n\n")).contains("unit line"));
    assert!(symbol_err(raw("/你好\n\n")).contains("unit line"));
    assert!(symbol_err(raw("1你好\n\n")).contains("unit line"));
    assert!(symbol_err(raw("0你好\n3\n\n\n\n")).contains("unit line"));
    assert!(symbol_err(raw("0你好\n2\n\n\n\n")).contains("twice"));
    assert!(symbol_err(raw("0你好\nx\n")).contains("the cost"));
    assert!(symbol_err(|v| v["runs"]["row_cost"] = json!("1")).contains("invalid type"));
    assert!(symbol_err(|v| _ = v["runs"].as_object_mut().unwrap().remove("row_cost")).contains("row_cost"));
    assert!(text_err(raw("0東京\n-1\nトーキョー")).contains("model row"));
    assert!(text_err(raw("0東京\n\nトーキョー\t%0\tx")).contains("model row"));
    // A row is a lead or a follower, a lemma row neither.
    assert!(text_err(raw("0東京\n\nトーキョー\t<\t>")).contains("model row"));
    assert!(text_err(raw("0東京\n\nトーキョー\t<\t<")).contains("model row"));
    assert!(text_err(raw("0書く\n\nカク\t%0\t<")).contains("model row"));
    assert!(symbol_err(|v| v["runs"]["codec"]["char_symbols"] = json!("bu4 nope")).contains("unknown symbol"));
    assert!(symbol_err(|v| v["runs"]["codec"]["kind"] = json!("bytes")).contains("unknown variant"));
    // A field of the other codec.
    assert!(symbol_err(|v| v["runs"]["codec"]["fold"] = json!([])).contains("unknown field"));
    assert!(text_err(|v| v["runs"]["codec"]["wide"] = json!(1)).contains("unknown field"));
    assert!(symbol_err(|v| v["runs"]["ipa"]["table"] = json!("ni3\t\tni\nni3\t\tni")).contains("twice"));
    assert!(symbol_err(|v| v["runs"]["ipa"]["table"] = json!("ni3\tx\tni")).contains("context"));
    assert!(symbol_err(|v| v["runs"]["codec"]["neutral"] = json!("x")).contains("neutral"));
    assert!(symbol_err(|v| v["runs"]["ipa"]["table"] = json!("ni3\tni")).contains("ipa line"));
    assert!(symbol_err(|v| v["runs"]["cost_scale"] = json!(0.0)).contains("cost_scale"));
    // Costs that cost_scale makes infinite: of a row, row_cost, a character.
    let scaled = |x: f64, row: &'static str, row_cost: f64| {
        move |v: &mut Value| {
            (v["runs"]["cost_scale"], v["runs"]["row_cost"]) = (json!(x), json!(row_cost));
            v["runs"]["rows"] = json!(packed(&format!("你好\t{row}\t\n点儿\t1\t. r\n长大\t1\t|zhang3 .")));
        }
    };
    assert!(symbol_err(scaled(1e300, "1e10", 1.0)).contains("times cost_scale"));
    assert!(symbol_err(scaled(1e300, "1", 1e10)).contains("times cost_scale"));
    assert!(symbol_err(scaled(1e308, "1", 1.0)).contains("model character"));
    assert!(symbol_err(|v| v["runs"]["extra"] = json!(1)).contains("unknown field"));
    let long = |v: &mut Value| v["runs"]["rows"] = json!(packed(&format!("{}\t1\t", "你".repeat(65))));
    assert!(symbol_err(long).contains("over 64 characters"));
    // A unit line that keeps a long unit before it: refused at the unit, not after the table.
    let kept = |v: &mut Value| {
        v["runs"]["rows"] = json!(format!("0{}\n{}好\n\n\n\n", "你".repeat(64), char::from_u32(0x30 + 64).unwrap()));
    };
    assert!(symbol_err(kept).contains("over 64 characters"));
    // The character table: the class code of no class, a default past char_symbols, a truncated table.
    let table = |rows: &[(char, u64, u64, u64)]| {
        let s = [("edges", edge_table(kind)), ("chars", chars(rows)), ("weights", WEIGHTS.to_vec())];
        Reader::new(&file(symbol_model(), &s)).unwrap_err().to_string()
    };
    assert!(table(&[('你', 1, 1, 65536)]).contains("character table"));
    assert!(table(&[('你', 1, 10, 0)]).contains("character table"));
    let mut cut = chars(&CHARS);
    cut.pop();
    let s = [("edges", edge_table(kind)), ("chars", cut), ("weights", WEIGHTS.to_vec())];
    assert!(Reader::new(&file(symbol_model(), &s)).unwrap_err().to_string().contains("character table"));
    // The text codec: a compound code that does not fit its row, lemma rows, the chain section, a table context.
    assert!(text_err(rows("家結\t1\t!0v")).contains("model row"));
    assert!(text_err(rows("家結\t1\t!9v0")).contains("model row"));
    assert!(text_err(rows("書く\t1\tカク:NaN\t%0")).contains("model row"));
    assert!(text_err(rows("書く\t1\tカク\t%7")).contains("unknown class"));
    // A lemma form over 64 characters, and over FORMS forms (2,100 readings of 2,000 forms each).
    let lemma = |rows: String, conj: String| {
        move |v: &mut Value| {
            (v["runs"]["rows"], v["runs"]["codec"]["conjugation"]) = (json!(packed(&rows)), json!(conj))
        }
    };
    let long = format!("日\t2\tヒ|ニチ\n{}く\t1\tカク\t%0", "書".repeat(60));
    assert!(text_err(lemma(long, "#0\t1\t1\nくくくくくくくくくく\tク\t0".into())).contains("over 64 characters"));
    let many = format!("日\t2\tヒ|ニチ\n書く\t1\t{}\t%0", repeat("カク", 2100, "|"));
    let forms: String = (0..2000).map(|i| format!("\nく{i}\tク\t0")).collect();
    assert!(text_err(lemma(many, format!("#0\t1\t1{forms}"))).contains("forms"));
    let chain = |k: &'static str, x: Value| move |v: &mut Value| v["runs"]["codec"]["chain"][k] = x;
    assert!(text_err(chain("candidates", json!(0))).contains("candidates"));
    assert!(text_err(chain("readings", json!("結\tケツ::NaN,1,1"))).contains("chain"));
    assert!(text_err(chain("readings", json!("結\tケツ::1,1,1\n結\tユイ::1,1,1"))).contains("second"));
    assert!(text_err(chain("readings", json!("結\tケツ::1,1,1|ケツ:k:1,1,1"))).contains("twice"));
    assert!(text_err(chain("transitions", json!([0.0, 0.0]))).contains("transitions"));
    assert!(text_err(chain("edits", json!([["v", "middle", "voice"]]))).contains("place"));
    assert!(text_err(chain("edits", json!([["v", "first", "nope"]]))).contains("no map"));
    assert!(text_err(chain("repeat", json!(["々", "nope"]))).contains("no map"));
    assert!(text_err(|v| v["runs"]["ipa"]["table"] = json!("ッ\tコー\tk")).contains("context"));
    // The classes section: an unknown role, an empty range, a runs section without edge kinds.
    let role = symbol_err(|v| v["classes"]["roles"]["nope"] = json!([["a", "b"]]));
    assert!(role.contains("role \"nope\": unknown to this reader"), "{role}");
    // An unknown key, atom or row column is named.
    let key = symbol_err(|v| v["runs"]["nope"] = json!(1));
    assert!(key.starts_with("model key `nope`: unknown to this reader"), "{key}");
    let atom = symbol_err(|v| v["runs"]["blocks"][0]["templates"] = json!([["A", [["nope", 0, 0]], 1]]));
    assert!(atom.starts_with("model name `nope`: unknown to this reader"), "{atom}");
    let column = text_err(|v| v["runs"]["rows"] = json!(packed("東\t1\tトー\t@x")));
    assert!(column.contains("the column \"@x\": unknown to this reader"), "{column}");
    assert!(symbol_err(|v| v["classes"]["roles"]["stop"] = json!([["b", "a"]])).contains("empty"));
    assert!(text_err(|v| v["classes"]["kinds"] = json!([["b", "a", "K"]])).contains("empty"));
    let mut v = symbol_model();
    v["classes"].as_object_mut().unwrap().remove("edges");
    let s = [("chars", chars(&CHARS)), ("weights", WEIGHTS.to_vec())];
    assert!(Reader::new(&file(v, &s)).unwrap_err().to_string().contains("no edges"));
}

/// Malformed sections of the file give an error.
#[test]
fn malformed_files_are_errors() {
    let load = |v: Value, tail: &[u8]| {
        let mut b = serde_json::to_vec(&v).unwrap();
        b.push(0);
        b.extend(tail);
        Reader::new(&b).map(|_| ()).map_err(|e| e.to_string())
    };
    let edges = edge_table(kind);
    let mut tail = edges.clone();
    tail.push(1);
    let mut v = text_model();
    let with = |v: &mut Value, list: Value| v["binary"] = list;
    with(&mut v, json!([["edges", edges.len()], ["weights", 1]]));
    assert!(load(v.clone(), &tail).is_ok());
    with(&mut v, json!([["edges", edges.len()], ["weights", u64::MAX]]));
    assert!(load(v.clone(), &tail).unwrap_err().contains("truncated"));
    with(&mut v, json!([["edges", edges.len()], ["edges", 1]]));
    assert!(load(v.clone(), &tail).unwrap_err().contains("twice"));
    with(&mut v, json!([["edges", edges.len()]]));
    assert!(load(v.clone(), &tail).unwrap_err().contains("do not fill"));
    with(&mut v, json!([["edges", edges.len()], ["weights", 1], ["other", 1]]));
    tail.push(0);
    assert!(load(v.clone(), &tail).unwrap_err().contains("names it"));
    // An edge table that does not reach U+10FFFF, or names an unknown kind.
    let short = |b: Vec<u8>| {
        let mut v = text_model();
        v["binary"] = json!([["edges", b.len()], ["weights", 1]]);
        let mut tail = b;
        tail.push(1);
        load(v, &tail).unwrap_err()
    };
    assert!(short(edge_table(kind)[..edges.len() - 2].to_vec()).contains("edge table"));
    assert!(short(edge_table(|c| if c == 'a' { 9 } else { 2 })).contains("edge table"));
}

/// A model without runs needs its CRF and the classes, spelling and marks sections. A mark is one phone.
#[test]
fn crf_models_are_strict() {
    let mut v = json!({"spelling": spelling(), "letters": {}, "transitions": [], "stress_weights": [],
                       "stress_onsets": [], "classes": {"roles": {}}, "marks": {"items": ["ˈ"]}});
    assert!(Reader::new(&serde_json::to_vec(&v).unwrap()).is_ok());
    for section in ["classes", "spelling", "marks"] {
        let mut without = v.clone();
        without.as_object_mut().unwrap().remove(section);
        assert!(Reader::new(&serde_json::to_vec(&without).unwrap()).unwrap_err().to_string().contains(section));
    }
    let mut two = v.clone();
    two["marks"]["items"] = json!(["ˈ a"]);
    assert!(Reader::new(&serde_json::to_vec(&two).unwrap()).unwrap_err().to_string().contains("model mark"));
    v.as_object_mut().unwrap().remove("letters");
    let err = Reader::new(&serde_json::to_vec(&v).unwrap()).unwrap_err().to_string();
    assert!(err.contains("a model needs either runs, or letters"), "{err}");
}

/// A spaced model with the letters a and b, each read as itself, after change.
fn crf_model(change: impl FnOnce(&mut Value)) -> Result<Reader, String> {
    let mut v = json!({"spelling": spelling(), "transitions": [], "stress_weights": [], "stress_onsets": [],
                       "letters": {"a": {"labels": ["a"], "rows": {}}, "b": {"labels": ["b"], "rows": {}}},
                       "classes": {"roles": {}}, "marks": {"items": []}});
    change(&mut v);
    Reader::new(&serde_json::to_vec(&v).unwrap()).map_err(|e| e.to_string())
}

/// A letter needs a label, the CRF takes its first one by default.
#[test]
fn letter_without_labels_is_an_error() {
    assert_eq!(crf_model(|_| {}).unwrap().ipa("ab ba"), "ab ba");
    assert!(crf_model(|v| v["letters"]["b"]["labels"] = json!([])).unwrap_err().contains("no labels"));
}

/// The reader drops joiners from a word, and the loader from a key (scan.rs unjoined), so both match with or without.
#[test]
fn keys_lose_their_joiners() {
    let r = crf_model(|v| v["exceptions"] = json!({"ab\u{200c}ba": "b a"})).unwrap();
    for w in ["abba", "ab\u{200c}ba", "a\u{ad}bba", "ab\u{200d}b\u{2060}a"] {
        assert_eq!(r.ipa(w), "ba", "{w:?}");
    }
}

/// Values that would read wrong are refused at load, and the message names the section and the value.
#[test]
fn bad_values_are_errors() {
    let compound = json!({"parts": [], "bigram": {"*": {"a": 1}}, "stress_first": false, "p_whole": 0.5,
                          "p_new": 0.1, "gate": 0.9, "onsets": [], "codas": [], "min_hyphen_part": 2, "min_new": 2});
    assert!(crf_model(|v| v["compound"] = compound.clone()).is_ok());
    for (key, x) in [("p_whole", 1.5), ("p_new", -0.1), ("gate", 2.0)] {
        let mut c = compound.clone();
        c[key] = json!(x);
        assert!(crf_model(|v| v["compound"] = c).unwrap_err().contains(&format!("compound {key}")));
    }
    let mut c = compound.clone();
    c["bigram"] = json!({"a": {"b": 1}});
    assert!(crf_model(|v| v["compound"] = c).unwrap_err().contains("no row for any letter"));
    for bigram in [json!({"*": {"a": 1}, "a": {}}), json!({"*": {"a": 1, "b": -1}})] {
        let mut c = compound.clone();
        c["bigram"] = bigram;
        assert!(crf_model(|v| v["compound"] = c).unwrap_err().contains("empty row or a negative count"));
    }
    // An empty hyphen part (ab--cd) would be a piece without letters.
    let mut c = compound.clone();
    c["min_hyphen_part"] = json!(0);
    assert!(crf_model(|v| v["compound"] = c).unwrap_err().contains("compound min_hyphen_part 0"));
    // A joined ending that starts with a letter, which scan never joins, and a middle that is no joined ending.
    let joined = |e: Value, m: Value| move |v: &mut Value| (v["joined_endings"], v["joined_middles"]) = (e, m);
    assert!(crf_model(joined(json!([":in"]), json!([":in"]))).is_ok());
    let err = crf_model(joined(json!(["in"]), json!([]))).unwrap_err();
    assert!(err.contains("joined_endings in: starts with a letter"), "{err}");
    assert!(crf_model(joined(json!([":in"]), json!(["*in"]))).unwrap_err().contains("joined_middles *in"));
    // A host phone under two forms of an ending, a respell rule at both ends, a proclitic with a second apostrophe.
    let two = |v: &mut Value| v["endings"] = json!({"s": {"s": [], "z": ["a"], "x": ["a"]}});
    assert!(crf_model(two).unwrap_err().contains("ending s: the host phone \"a\" listed twice"));
    assert!(crf_model(|v| v["respell"] = json!([["^ab$", "x"]])).unwrap_err().contains("second anchor"));
    assert!(crf_model(|v| v["clitics"] = json!({"a'b'": "a"})).unwrap_err().contains("clitic a'b': an apostrophe"));
    // Over 2,048 labels in all (a has n, b one), whose transitions would take over 64 MiB.
    let labels =
        |n: usize| move |v: &mut Value| v["letters"]["a"]["labels"] = (0..n).map(|i| json!(i.to_string())).collect();
    assert!(crf_model(labels(100)).is_ok());
    assert!(crf_model(labels(2048)).unwrap_err().contains("over 2048 labels"));
    // A JSON array, which serde would read as a File by position, and bytes that are no UTF-8 and hold no NUL.
    assert!(Reader::new(b"[1,2]").err().unwrap().to_string().contains("no JSON object"));
    let utf8 = Reader::new(&[b'{', 0xff]).err().unwrap().to_string();
    assert!(utf8.contains("no UTF-8 text (") && !utf8.contains("NUL"), "{utf8}");
    assert!(crf_model(|v| v["nope"] = json!(2)).unwrap_err().starts_with("model key `nope`: unknown"));
    assert!(crf_model(|v| v["marks"]["items"] = json!(["ˈ", "ˌ", "ˈ"])).unwrap_err().contains("twice"));
    let stress = |v: &mut Value| v["stress_weights"] = json!([["BIAS", 1.0], ["BIAS", 2.0]]);
    assert!(crf_model(stress).unwrap_err().contains("stress_weights key BIAS: twice"));
    assert!(crf_model(|v| v["respell"] = json!([["^", "x"]])).unwrap_err().contains("respell"));
    assert!(crf_model(|v| v["roman_endings"] = json!(["e", ""])).unwrap_err().contains("roman_endings"));
    assert!(crf_model(|v| v["roman_numerals"] = json!({"I": 1, "V": 0})).unwrap_err().contains("roman_numerals V"));
    assert!(crf_model(|v| v["roman_numerals"] = json!({"I": 1, "V": 5})).is_ok());
    assert!(crf_model(|v| v["joined_endings"] = json!([""])).unwrap_err().contains("joined_endings"));
    let ending = |hosts: Value| move |v: &mut Value| v["endings"] = json!({"-s": {"s": [], "z": hosts}});
    assert!(crf_model(ending(json!(["d"]))).is_ok());
    assert!(crf_model(ending(json!(["t t"]))).unwrap_err().contains("not one phone"));
    let context =
        |l: &str| json!({"sets": {}, "initial": {}, "liaison": {"a": l}, "tables": {}, "rules": [], "phrases": []});
    assert!(crf_model(|v| v["context"] = context("z")).is_ok());
    assert!(crf_model(|v| v["context"] = context("z z")).unwrap_err().contains("not one phone"));
    // A class phone and a pair map phone with any whitespace inside, a tab as a space, are not one phone.
    let phones = |p: &str| {
        let mut c = context("z");
        c["phones"] = json!({"V": [p]});
        c["pairs"] = json!({"m": {format!("{p} b"): ["", "b"]}});
        c
    };
    assert!(crf_model(|v| v["context"] = phones("a")).is_ok());
    for p in ["a b", "a\tb", "a\u{a0}b"] {
        let class = phones(p);
        assert!(crf_model(|v| v["context"] = class).unwrap_err().contains("a class phone, is not one phone"), "{p:?}");
        let mut pair = phones("a");
        pair["pairs"] = json!({"m": {format!("{p} b"): ["", "b"]}});
        assert!(crf_model(|v| v["context"] = pair).unwrap_err().contains("not two phones"), "{p:?}");
    }
    assert!(crf_model(|v| v["spelling"]["stress"] = json!("lexical")).unwrap_err().contains("stress mark"));
    let label = |v: &mut Value| v["letters"]["a"]["rows"] = json!({"BIAS": {"x": 1.0}});
    assert!(crf_model(label).unwrap_err().contains("model letter a key BIAS: \"x\""));
    let wide = |v: &mut Value| v["letters"]["a"]["rows"] = json!({"WINDOW \u{1F600}": {"a": 1.0}});
    assert!(crf_model(wide).unwrap_err().contains("U+FFFF"));
    let gz = Reader::new(&[0x1f, 0x8b, 8, 0, 0xff]).err().unwrap().to_string();
    assert!(gz.contains("gzipped"), "{gz}");
    // A softmax header with a scale or min_p of nan, half a where of feet, part of the CRF.
    let head = |s: &'static str| move |v: &mut Value| v["runs"]["blocks"][0]["text"] = json!(s);
    assert!(symbol_err(head("#长\tchang2 zhang3\t1.0\tNaN\t0.6\nA<LATIN\nB>END")).contains("block line"));
    assert!(symbol_err(head("#长\tchang2 zhang3\t1.0\t0.1\tnan\nA<LATIN\nB>END")).contains("block line"));
    assert!(symbol_err(|v| v["runs"]["blocks"][4]["feet"]["where"] = json!(["3", ""])).contains("tone digits"));
    assert!(symbol_err(|v| v["letters"] = json!({})).contains("either runs, or letters"));
    // Bigram counts whose sum passes the i64 limit.
    let mut c = compound.clone();
    c["bigram"] = json!({"*": {"a": i64::MAX, "b": i64::MAX}});
    assert!(crf_model(|v| v["compound"] = c).unwrap_err().contains("bigram *: a sum past"));
    // A sum at the limit loads, and the segmenter adds the number of letters to it without an overflow.
    let mut c = compound.clone();
    (c["bigram"], c["onsets"], c["codas"]) = (json!({"*": {"a": i64::MAX}}), json!([""]), json!(["b"]));
    let vowel =
        |v: &mut Value| (v["spelling"]["vowel_letters"], v["spelling"]["vowel_phones"]) = (json!(["a"]), json!(["a"]));
    let g = crf_model(|v| (v["compound"], _) = (c, vowel(v))).unwrap();
    assert_eq!(g.read("abab", 2).unwrap()[0].reading.ipa(), "abab");
    // A phone list of more than 1024 bytes (load.rs PHONES), which a long token would read past what Packed holds.
    let long = "a".repeat(1025);
    assert!(crf_model(|v| v["exceptions"] = json!({"x": "a".repeat(1024)})).is_ok());
    assert!(crf_model(|v| v["exceptions"] = json!({"x": long})).unwrap_err().contains("reading: 1025 bytes"));
    assert!(crf_model(|v| v["letters"]["a"]["labels"] = json!([long])).unwrap_err().contains("letter a label"));
    assert!(crf_model(|v| v["letter_forms"] = json!({"a": [long]})).unwrap_err().contains("letter_forms a"));
    assert!(crf_model(|v| v["marks"]["items"] = json!([long])).unwrap_err().contains("model mark"));
    assert!(crf_model(|v| v["context"] = context(&long)).unwrap_err().contains("liaison"));
    assert!(symbol_err(|v| v["runs"]["gap"] = json!(long)).contains("runs gap"));
    assert!(symbol_err(|v| v["runs"]["ipa"]["table"] = json!(format!("ni\t\t{long}"))).contains("ipa key ni"));
    // A reading of over 7 characters per character (runs.rs READING), which a long run would read past what Packed
    // holds: a row, a lemma form and a chain reading.
    let row = |r: String| move |v: &mut Value| v["runs"]["rows"] = json!(packed(&format!("{TEXT_ROWS}\n{r}")));
    assert!(text_with(row(format!("ぬぬ\t1\t{}", "ヌ".repeat(14))), &[1]).is_ok());
    assert!(text_err(row(format!("ぬぬ\t1\t{}", "ヌ".repeat(15)))).contains("over 7 characters per character"));
    let lemma = |v: &mut Value| {
        v["runs"]["codec"]["conjugation"] = json!("#0\t1\t0\nく\tク\t0\n\t\t0.5");
        row(format!("ぬく\t1\t{}\t%0", "ヌ".repeat(13)))(v);
    };
    let err = text_err(lemma);
    assert!(err.contains("model lemma ぬく: the form ぬ, over 7"), "{err}");
    let chain =
        |v: &mut Value| v["runs"]["codec"]["chain"]["readings"] = json!("結\tケツケツケツケツ::5,5,5\n家\tカ::5,5,5");
    assert!(text_err(chain).contains("model chain line \"結"));
    // A field twice in a file with binary sections.
    let s = [("edges", edge_table(kind)), ("chars", chars(&CHARS)), ("weights", WEIGHTS.to_vec())];
    let mut twice = file(symbol_model(), &s);
    let end = twice.iter().position(|&b| b == 0).unwrap() - 1;
    twice.splice(end..end, br#","marks":null,"marks":null"#.iter().copied());
    assert!(Reader::new(&twice).err().unwrap().to_string().contains("duplicate field `marks`"));
}

/// BREAK and STOP keep the bounds where a chain of words ends, which a rule of gap hyphen never sees.
#[test]
fn hyphen_rule_with_a_chain_end_is_an_error() {
    let context = |next: &str| {
        json!({"sets": {}, "initial": {}, "liaison": {}, "tables": {}, "phrases": [],
               "rules": [{"gap": "hyphen", "next": [next], "then": "keep"}]})
    };
    for end in ["BREAK", "STOP"] {
        assert!(crf_model(|v| v["context"] = context(end)).unwrap_err().contains("gap hyphen"));
    }
}

/// Of two dotted keys with one dotless form, the one with fewer dots gives the reading of that form.
#[test]
fn dotless_form_of_two_keys() {
    let x = crf_model(|v| v["exceptions"] = json!({"a.b.": "a . b", "ab.": "b a"})).unwrap();
    assert_eq!(x.ipa("ab"), "ba");
}

#[cfg(feature = "models")]
mod real {
    //! The shipped run models of zh-CN, ja-JP and yue-HK.
    use super::*;
    use std::io::Read;

    /// The gunzipped bytes of the shipped model of tag.
    fn model(tag: &str) -> Vec<u8> {
        let path = format!("{}/tinyg2p/models/{tag}.model.gz", env!("CARGO_MANIFEST_DIR"));
        let gz = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut out = vec![];
        flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut out).unwrap();
        out
    }

    /// Text that mixes runs with digits, Latin letters, punctuation and characters the models cannot read.
    const SAMPLE: &str = "我有3个apple。东京の学校に行った。銀行㐂你好½Ⓐ「結構」がっこう我哋今日去飲茶";

    /// Truncated and bit-flipped zh, ja and yue files give an error or a reader, never a panic.
    #[test]
    fn damaged_files_do_not_panic() {
        for name in ["zh-CN", "ja-JP", "yue-HK"] {
            let b = model(name);
            let nul = b.iter().position(|&x| x == 0).unwrap();
            let mut cases: Vec<Vec<u8>> = vec![];
            for k in 0..40 {
                cases.push(b[..b.len() * k / 40].to_vec());
            }
            cases.extend([b[..nul].to_vec(), b[..nul + 1].to_vec(), b[..b.len() - 1].to_vec()]);
            // Bit flips at places spread over the JSON text and the sections.
            let mut x: u64 = 0x2545F4914F6CDD1D;
            for k in 0..24 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let at = if k % 2 == 0 { x as usize % nul } else { nul + 1 + x as usize % (b.len() - nul - 1) };
                let mut c = b.clone();
                c[at] ^= 1 << (x >> 61);
                cases.push(c);
            }
            for (k, c) in cases.iter().enumerate() {
                let run = std::panic::catch_unwind(|| Reader::new(c).map(|r| r.ipa(SAMPLE)));
                assert!(run.is_ok(), "{name} case {k} panics");
            }
        }
    }

    /// A merged 儿 whose symbol before it has no merged form reads alone, as er.
    #[test]
    fn zh_merged_without_a_form_reads_alone() {
        let z = Reader::new(&model("zh-CN")).unwrap();
        assert_eq!(z.ipa("路儿儿"), "lə˞˥˩ ə˞˧˥");
        assert_eq!(z.ipa("儿儿"), "ə˞˧˥ ə˞˧˥");
        assert_eq!(z.ipa("呣儿"), "m̩˧˥ ə˞˧˥");
        assert_eq!(z.ipa("㐂儿"), "㐂 ə˞˧˥");
    }

    /// A run over 128 letters is cut into pieces that lose no letter.
    #[test]
    fn zh_long_runs() {
        let z = Reader::new(&model("zh-CN")).unwrap();
        assert_eq!(z.ipa(&"很".repeat(6200)).matches("xən").count(), 6200);
    }

    /// s with each <U+XXXX> replaced by that character. The cases write U+F900 so, since an editor may normalise it.
    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find("<U+") {
            let end = i + rest[i..].find('>').unwrap();
            out.push_str(&rest[..i]);
            out.push(char::from_u32(u32::from_str_radix(&rest[i + 3..end], 16).unwrap()).unwrap());
            rest = &rest[end + 1..];
        }
        out + rest
    }

    /// A foreign word stays as written until the model of its tag is given. An unknown tag, or one given twice, is an
    /// error.
    #[test]
    fn foreign_words_read_with_the_given_model() {
        let r = Reader::new(&model("zh-CN")).unwrap();
        assert_eq!(r.foreign(), ["en-US"]);
        assert_eq!(r.ipa("用iPhone"), "jʊŋ˥˩ iPhone");
        let en = Reader::new(&model("en-US")).unwrap();
        assert!(r.read_foreign("en-GB", &en).is_err());
        r.read_foreign("en-US", &en).unwrap();
        assert_eq!(r.ipa("用iPhone"), "jʊŋ˥˩ ˈaɪfoʊn");
        assert!(r.read_foreign("en-US", &en).is_err());
        assert!(en.foreign().is_empty());
    }

    /// The cases of tests/runs_cases.tsv. Each model reads its foreign words with the shipped models of their tags.
    #[test]
    fn runs_cases() {
        assert_eq!(unescape("a<U+F900>b"), "a\u{F900}b");
        let path = format!("{}/tests/runs_cases.tsv", env!("CARGO_MANIFEST_DIR"));
        let mut readers: std::collections::HashMap<String, Reader> = Default::default();
        let mut wrong = vec![];
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // A line without words may leave out its empty spans column.
            let (m, text, want, spans) = match line.split('\t').collect::<Vec<_>>()[..] {
                [m, text, want] => (m, text, want, ""),
                [m, text, want, spans] => (m, text, want, spans),
                _ => panic!("{line}"),
            };
            let r = readers.entry(m.to_string()).or_insert_with(|| Reader::language(m).unwrap());
            let (text, want) = (&unescape(text), unescape(want));
            let got = r.ipa(text);
            let chars = |b: usize| text[..b].chars().count();
            let words = r.read(text, 1).unwrap();
            let got_spans: Vec<String> = words.iter().map(|w| format!("{}-{}", chars(w.start), chars(w.end))).collect();
            if got != want || got_spans.join(" ") != spans {
                wrong.push(format!("{m} {text:?}: {got:?} {got_spans:?}, want {want:?} {spans:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
