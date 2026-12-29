//! Run models: small hand-built models of the symbol codec (zh-like) and the text codec (ja-like), then the shipped
//! models (with --features models).

use serde_json::{Value, json};
use tinyg2p::G2P;

/// The spelling section of a model without letters.
fn spelling() -> Value {
    json!({"vowel_letters": [], "hiatus": [], "onset_letters": [""], "closing_letters": [], "lengthening_letters": [],
           "final_consonant_open": false, "stress_final_consonant_open": false, "classes": {}, "stress": "none",
           "vowel_phones": [], "form": "nfc", "apostrophe": false})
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

/// The parts of a model file as JSON pointers, but the texts of the blocks.
const PARTS: [&str; 13] = [
    "/classes/edges/table",
    "/runs/codec/chars",
    "/runs/codec/chain/readings",
    "/runs/codec/chain/gloss",
    "/runs/rows",
    "/runs/weights",
    "/runs/ipa/table",
    "/heteronyms/weights",
    "/crf/rows",
    "/crf/transitions",
    "/crf/stress",
    "/known",
    "/exceptions",
];

/// The bytes of a model file. v holds each part in its place: a text, bytes, or a table as rows of columns or as a map.
fn file(mut v: Value) -> Vec<u8> {
    let mut tail = vec![];
    let mut put = |x: &mut Value, part: Vec<u8>| {
        *x = json!([tail.len(), part.len()]);
        tail.extend(part);
    };
    for x in v.pointer_mut("/runs/blocks").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(x) = x.get_mut("text") {
            let lines: Vec<String> = x.as_str().unwrap().lines().map(|l| format!("0{l}")).collect();
            put(x, lines.join("\n").into());
        }
    }
    for x in PARTS {
        let Some(x) = v.pointer_mut(x) else { continue };
        let table = |rows: Vec<Vec<&str>>| {
            let columns = 0..rows.first().map_or(0, Vec::len);
            let line = |(c, r): (usize, &Vec<&str>)| if c == 0 { format!("0{}", r[0]) } else { r[c].to_string() };
            columns.flat_map(|c| rows.iter().map(move |r| line((c, r)))).collect::<Vec<_>>().join("\n").into()
        };
        let part = match &*x {
            Value::String(s) => s.clone().into(),
            Value::Object(m) => table(m.iter().map(|(k, w)| vec![&k[..], w.as_str().unwrap()]).collect()),
            Value::Array(a) if a.iter().all(Value::is_number) => a.iter().map(|b| b.as_u64().unwrap() as u8).collect(),
            rows => table(serde::Deserialize::deserialize(rows).unwrap()),
        };
        put(x, part);
    }
    let mut out = serde_json::to_vec(&v).unwrap();
    out.push(0);
    out.extend(tail);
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
            "edges": {"names": ["DIGIT", "LATIN", "OTHER"], "table": edge_table(kind)}
        },
        "runs": {
            "unknown": 10.0,
            "cost_scale": 1.0,
            "codec": {"kind": "symbols", "chars": chars(&CHARS),
                      "char_symbols": "bu4 ni3 er2 da4 hao3 shi4 dian3 qi3 chang2", "join": "r"},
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
            "weights": WEIGHTS,
            "ipa": {"table": "ni\t\tn i\nhao\t\tx au\nbu\t\tp u\nshi\t\tʂ ɨ\ndian\t\tt j ɛ n\ndianr\t\tt j ɐ˞\n\
                              er\t\tɚ\nchang\t\tʈʂʰ a ŋ\nzhang\t\tʈʂ a ŋ\nda\t\tt a\nqi\t\ttɕʰ i\n\
                              1\t\t˥\n2\t\t˧˥\n3\t\t˨˩˦\n4\t\t˥˩"}
        }
    })
}

/// The symbol model after change, with the weights w, loaded.
fn symbol_with(change: impl FnOnce(&mut Value), w: &[u8]) -> Result<G2P, String> {
    let mut v = symbol_model();
    change(&mut v);
    v["runs"]["weights"] = json!(w);
    G2P::from_bytes(&file(v)).map_err(|e| e.to_string())
}

fn symbols() -> G2P {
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
            "edges": {"names": ["DIGIT", "LATIN", "OTHER"], "table": edge_table(kind)},
            "kinds": [["一", "鿿", "K"], ["ぁ", "ゟ", "H"]],
            "other_kind": "T"
        },
        "runs": {
            "unknown": 10.0,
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
            "weights": [1],
            "ipa": {"table": "ト\t\tt o\nキョ\t\tkʲ o\nノ\t\tn o\nガ\t\tɡ a\nッ\tコ\tk\nッ\t\tʔ\nコ\t\tk o\nウ\t\tɯ\n\
                              ヒ\t\tç i\nニ\t\tɲ i\nチ\t\ttɕ i\nケ\t\tk e\nツ\t\tts ɯ\nカ\t\tk a\nゲ\t\tɡ e\nク\t\tk ɯ\n\
                              キ\t\tk i\nイ\t\ti\nエ\t\te\nネ\t\tn e\nェ\t\te\nネェ\t\tn eː\nー\t\t+ː\nー\t<ー\t\n\
                              ー\t<ッ\t",
                    "cross": "ェョ"}
        }
    })
}

fn text_with(change: impl FnOnce(&mut Value), w: &[u8]) -> Result<G2P, String> {
    let mut v = text_model();
    change(&mut v);
    v["runs"]["weights"] = json!(w);
    G2P::from_bytes(&file(v)).map_err(|e| e.to_string())
}

fn text_reader() -> G2P {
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
    assert_eq!(z.ipa("你好"), "ni˧˥xau˨˩˦");
    assert_eq!(z.ipa("好你"), "xau˧˥ ni˨˩˦");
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
    assert_eq!(z.ipa("不好"), "pu˥˩ xau˨˩˦");
    // The label hao1 on 好 before a digit.
    assert_eq!(z.ipa("好3"), "xau˥ 3");
    assert_eq!(z.ipa("好"), "xau˨˩˦");
}

/// The rows layout: 你好点儿 keeps the two characters of 你好, and an empty cost is row_cost. At cost 3 it is one unit when
/// the other rows cost 5 each, and two units when they cost 1 each.
#[test]
fn rows_are_front_coded_with_a_row_cost() {
    let with = |row_cost: f64| {
        let rows = "0你好\n2点儿\n0点儿\n0长大\n\n3\n\n\n\n\n. r\n|zhang3 .";
        symbol_with(|v| (v["runs"]["rows"], v["runs"]["row_cost"]) = (json!(rows), json!(row_cost)), &WEIGHTS).unwrap()
    };
    assert_eq!(with(5.0).ipa("你好点儿"), "ni˧˥xau˧˥tjɛn˨˩˦ɚ˧˥");
    assert_eq!(with(1.0).ipa("你好点儿"), "ni˧˥xau˧˥ tjɐ˞˨˩˦");
}

/// A symbol codec without symbols reads as a symbol codec: each character without a symbol stays as written.
#[test]
fn symbol_codec_without_symbols() {
    let bare = |v: &mut Value| {
        let runs = &mut v["runs"];
        (runs["codec"]["char_symbols"], runs["ipa"]["table"]) = (json!(""), json!(""));
        (runs["rows"], runs["blocks"]) = (json!(packed("你好\t1\t")), json!([]));
        runs["codec"]["chars"] = json!(chars(&[('你', 6, 0, 0), ('好', 6, 0, 0)]));
    };
    assert_eq!(symbol_with(bare, &[]).unwrap().ipa("你好"), "你好");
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
    assert_eq!(z.ipa("好不是"), "xau˥ pu˧˥ ʂɨ˥˩");
    assert_eq!(z.ipa("好是不"), "xau˥ ʂɨ˥˩ pu˥˩");
    assert_eq!(z.ipa("好是是"), "xau˨˩˦ ʂɨ˥˩ ʂɨ˥˩");
    assert_eq!(z.ipa("不是好"), "pu˧˥ ʂɨ˥˩ xau˨˩˦");
    // At most b units, the run edge, and the other side.
    assert_eq!(bag(1, 1).unwrap().ipa("好不是"), "xau˨˩˦ pu˧˥ ʂɨ˥˩");
    assert!(z.ipa("好不,是").starts_with("xau˨˩˦"));
    assert_eq!(bag(-1, 8).unwrap().ipa("不是好"), "pu˧˥ ʂɨ˥˩ xau˥");
    // Classes: 长 has class 2. A unit without a class gives -.
    let class = block(json!(["A", [["class", 1, 0]], 8]), "#好\t- hao1\t-0.5\t1\t0\nA2");
    let z = symbol_with(class, &WEIGHTS).unwrap();
    assert_eq!(z.ipa("好长"), "xau˥ ʈʂʰaŋ˧˥");
    assert_eq!(z.ipa("好不"), "xau˨˩˦ pu˥˩");
}

/// read gives one word per unit, with the other readings where a block or the shares chose. A foreign word (3a) has no
/// reading, so read leaves it out.
#[test]
fn read_gives_units() {
    let words = symbols().read("你好不是3a长大", 3).unwrap();
    let got: Vec<(usize, usize, &str)> = words.iter().map(|w| (w.start, w.end, w.ipa())).collect();
    let want = [(0, 6, "ni˧˥xau˨˩˦"), (6, 9, "pu˧˥"), (9, 12, "ʂɨ˥˩"), (14, 20, "ʈʂaŋ˨˩˦ta˥˩")];
    assert_eq!(got, want);
    let p: Vec<(f64, usize)> = words.iter().map(|w| (w.p, w.alternatives.len())).collect();
    let block = 1.0 / (1.0 + (-1.0_f64).exp());
    let want = [(0.5, 1), (block, 1), (1.0, 0), (block, 1)];
    assert!(p.iter().zip(want).all(|(x, y)| (x.0 - y.0).abs() < 1e-12 && x.1 == y.1), "{p:?}");
    let words = text_reader().read("東京の学校", 1).unwrap();
    let got: Vec<(usize, usize, &str)> = words.iter().map(|w| (w.start, w.end, w.ipa())).collect();
    assert_eq!(got, [(0, 6, "toːkʲoː"), (6, 9, "no"), (9, 15, "ɡakkoː")]);
}

/// A run over 128 letters is cut into pieces and reads as the uncut run when the cut falls between units.
#[test]
fn long_runs_are_cut() {
    assert_eq!(symbols().ipa(&"你好".repeat(1000)), repeat("ni˧˥xau˨˩˦", 1000, " "));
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
    assert_eq!(z.ipa("你\u{200b}好"), "ni˧˥xau˨˩˦");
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
    let got: Vec<(usize, usize, &str)> = words.iter().map(|w| (w.start, w.end, w.ipa())).collect();
    assert_eq!(got, [(0, 9, "ʈʂʰaŋ˧˥ta˥˩")]);
}

/// The edge kind of the character beyond a run comes from the model's table, not from Unicode properties.
#[test]
fn edge_kinds_come_from_the_model() {
    let z = symbols();
    assert_eq!(z.ipa("好½"), "xau˨˩˦ ½");
    assert_eq!(z.ipa("好Ⓐ"), "xau˨˩˦ Ⓐ");
    assert_eq!(z.ipa("好\u{1c}"), "xau˥\u{1c}");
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
    assert_eq!(z.ipa("你㐂好"), "ni˨˩˦ 㐂 xau˨˩˦");
    assert_eq!(z.ipa("㐂"), "㐂");
    assert_eq!(z.ipa("你3a"), "ni˨˩˦ 3a");
    assert_eq!(z.ipa("你、好"), "ni˨˩˦、xau˨˩˦");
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

/// A spaced model with the letters a and b, each read as itself, after change.
fn crf_model(change: impl FnOnce(&mut Value)) -> Result<G2P, String> {
    let letters = json!({"a": ["a"], "b": ["b"]});
    let mut v = json!({"spelling": spelling(), "stress_onsets": [], "classes": {"roles": {}},
                       "crf": {"letters": letters, "rows": [], "transitions": [], "stress": []}});
    change(&mut v);
    G2P::from_bytes(&file(v)).map_err(|e| e.to_string())
}

/// The reader drops joiners from a word, and the loader from a key (scan.rs unjoined), so both match with or without.
#[test]
fn keys_lose_their_joiners() {
    let r = crf_model(|v| v["exceptions"] = json!({"ab\u{200c}ba": "b a"})).unwrap();
    for w in ["abba", "ab\u{200c}ba", "a\u{ad}bba", "ab\u{200d}b\u{2060}a"] {
        assert_eq!(r.ipa(w), "ba", "{w:?}");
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
    //! The shipped models.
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

    /// Truncated and bit-flipped files give an error or a reader, never a panic.
    #[test]
    fn damaged_files_do_not_panic() {
        for name in ["zh-CN", "ja-JP", "yue-HK", "en-US", "ko-KR"] {
            let b = model(name);
            let nul = b.iter().position(|&x| x == 0).unwrap();
            let mut cases: Vec<Vec<u8>> = vec![];
            for k in 0..40 {
                cases.push(b[..b.len() * k / 40].to_vec());
            }
            cases.extend([b[..nul].to_vec(), b[..nul + 1].to_vec(), b[..b.len() - 1].to_vec()]);
            // Bit flips at places spread over the JSON text and the parts.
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
                let run = std::panic::catch_unwind(|| G2P::from_bytes(c).map(|r| r.ipa(SAMPLE)));
                assert!(run.is_ok(), "{name} case {k} panics");
            }
        }
    }

    /// A merged 儿 whose symbol before it has no merged form reads alone, as er.
    #[test]
    fn zh_merged_without_a_form_reads_alone() {
        let z = G2P::from_bytes(&model("zh-CN")).unwrap();
        assert_eq!(z.ipa("路儿儿"), "lə˞˥˩ ə˞˧˥");
        assert_eq!(z.ipa("儿儿"), "ə˞˧˥ ə˞˧˥");
        assert_eq!(z.ipa("呣儿"), "m̩˧˥ ə˞˧˥");
        assert_eq!(z.ipa("㐂儿"), "㐂 ə˞˧˥");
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

    /// A foreign word stays as written until its model is given. A second one is an error, and so are a model with
    /// foreign words of its own and one for a model without foreign words.
    #[test]
    fn foreign_words_read_with_the_given_model() {
        let r = G2P::from_bytes(&model("zh-CN")).unwrap();
        assert_eq!(r.foreign(), Some("en-US"));
        assert_eq!(r.ipa("用iPhone"), "jʊŋ˥˩ iPhone");
        let en = G2P::from_bytes(&model("en-US")).unwrap();
        assert!(r.read_foreign(&r).is_err());
        r.read_foreign(&en).unwrap();
        assert_eq!(r.ipa("用iPhone"), "jʊŋ˥˩ ˈaɪfoʊn");
        assert!(r.read_foreign(&en).is_err());
        assert!(en.foreign().is_none() && en.read_foreign(&r).is_err());
    }

    /// The cases of tests/runs_cases.tsv. Each model reads its foreign words with the shipped model it names.
    #[test]
    fn runs_cases() {
        assert_eq!(unescape("a<U+F900>b"), "a\u{F900}b");
        let path = format!("{}/tests/runs_cases.tsv", env!("CARGO_MANIFEST_DIR"));
        let mut readers: std::collections::HashMap<String, G2P> = Default::default();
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
            let r = readers.entry(m.to_string()).or_insert_with(|| G2P::load(m).unwrap());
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
