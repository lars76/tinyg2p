//! The number pass (stages/numbers.rs) on the shipped models: each text reads as the same text with its numbers in
//! words. Rows with their IPA are in cases.tsv.
#![cfg(feature = "models")]

use std::collections::HashMap;
use std::io::Read;
use tinyg2p::G2P;

/// The shipped model of tag with the numbers section sec in place of its own (none for None).
fn with_section(tag: &str, sec: Option<serde_json::Value>) -> G2P {
    let dir = env!("CARGO_MANIFEST_DIR");
    let gz = std::fs::read(format!("{dir}/tinyg2p/models/{tag}.model.gz")).unwrap();
    let mut model = vec![];
    flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut model).unwrap();
    // The JSON text ends at the first NUL byte (a run model) or at the end of the file.
    let end = model.iter().position(|&b| b == 0).unwrap_or(model.len());
    let mut head: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&model[..end]).unwrap();
    head.remove("numbers");
    if let Some(sec) = sec {
        head.insert("numbers".into(), sec);
    }
    let mut out = serde_json::to_vec(&head).unwrap();
    out.extend_from_slice(&model[end..]);
    G2P::from_bytes(&out).unwrap()
}

/// The words of read: start, end and ipa.
fn words(r: &G2P, s: &str) -> Vec<(usize, usize, String)> {
    r.read(s, 3).unwrap().iter().map(|w| (w.start, w.end, w.ipa().to_string())).collect()
}

#[test]
fn numbers_read_as_their_words() {
    let mut readers: HashMap<&str, G2P> = HashMap::new();
    let mut wrong = vec![];
    for (tag, text, written) in [
        // Years, amounts and digits one by one.
        ("en-US", "In 1984 we", "In nineteen eighty-four we"),
        ("en-US", "1984 people", "one thousand nine hundred eighty-four people"),
        ("en-US", "more than 1984", "more than one thousand nine hundred eighty-four"),
        ("en-US", "in 2005", "in two thousand five"),
        ("en-US", "1,500 votes", "one thousand five hundred votes"),
        ("en-US", "10 000 people", "ten thousand people"),
        ("en-US", "3.14", "three point one four"),
        ("en-US", "0301234", "zero three zero one two three four"),
        ("en-US", "020 7946 0958", "zero two zero seven nine four six zero nine five eight"),
        ("en-US", "-5 and (+3)", "minus five and (plus three)"),
        ("de-DE", "Im Jahr 1965 kamen", "Im Jahr neunzehnhundertfünfundsechzig kamen"),
        ("de-DE", "im Jahr 1965 Menschen", "im Jahr tausendneunhundertfünfundsechzig Menschen"),
        ("de-DE", "Im Jahr 2010 200 Menschen", "Im Jahr zweitausendzehn zweihundert Menschen"),
        ("de-DE", "1,5 Mio. Euro", "eins Komma fünf Mio. Euro"),
        ("de-DE", "1,5 Punkte", "eins Komma fünf Punkte"),
        ("de-DE", "1,000 Leute", "tausend Leute"),
        ("de-DE", "10 000 Leute", "zehntausend Leute"),
        ("de-DE", "Seite 3 4", "Seite drei vier"),
        ("de-DE", "22.5 Punkte", "zweiundzwanzig Komma fünf Punkte"),
        ("de-DE", "Tel. 02351/9099-0", "Tel. null zwei drei fünf eins neun null neun neun null"),
        ("de-DE", "unter 04461-92110", "unter null vier vier sechs eins neun zwei eins eins null"),
        ("fr-FR", "Il a 22 ans", "Il a vingt-deux ans"),
        ("fr-FR", "80 euros", "quatre-vingts euros"),
        ("fr-FR", "1 000 000", "un million"),
        ("fr-FR", "3,05", "trois virgule zéro cinq"),
        ("fr-FR", "3,141", "trois virgule un quatre un"),
        ("zh-CN", "2020-2024年", "二零二零至二零二四年"),
        ("zh-CN", "1991到1993年", "一九九一到一九九三年"),
        ("zh-CN", "Chang 2002，", "Chang 二零零二，"),
        ("zh-CN", "2个人", "两个人"),
        ("zh-CN", "1025个", "一千零二十五个"),
        ("zh-CN", "2200万", "两千二百万"),
        ("zh-CN", "-5", "负五"),
        ("zh-CN", "110", "一百一十"),
        ("zh-CN", "110路", "幺幺零路"),
        ("zh-CN", "01105", "零幺幺零五"),
        ("zh-CN", "13912345678", "幺三九幺二三四五六七八"),
        ("zh-CN", "5%", "百分之五"),
        ("zh-CN", "１２３个", "一百二十三个"),
        // Ordinals and dates.
        ("en-US", "the 3rd time", "the third time"),
        ("en-US", "3 e-mails", "three e-mails"),
        ("en-US", "May 10-15", "May tenth to fifteenth"),
        ("de-DE", "am 3. Oktober", "am dritten Oktober"),
        ("de-DE", "der 3. Platz", "der dritte Platz"),
        ("de-DE", "Es war 1965. Dann", "Es war neunzehnhundertfünfundsechzig. Dann"),
        ("de-DE", "am 18.06.2023 in", "am achtzehnten Juni zweitausenddreiundzwanzig in"),
        ("de-DE", "Mittwoch, 6.9.", "Mittwoch, sechsten September."),
        ("fr-FR", "la 1re fois", "la première fois"),
        ("fr-FR", "1 heure et 21 minutes", "une heure et vingt et une minutes"),
        ("fr-FR", "21 000 personnes et 21 jours", "vingt et un mille personnes et vingt et un jours"),
        // Two numbers side by side.
        ("en-US", "from 1,000 200 came", "from one thousand two hundred came"),
        ("de-DE", "10.000 100.000", "zehntausend hunderttausend"),
        ("en-US", "1 000 000", "one million"),
        ("zh-CN", "第2个", "第二个"),
        // Money.
        ("en-US", "$1", "one dollar"),
        ("en-US", "$3.50 and $1.05", "three dollars and fifty cents and one dollar and five cents"),
        ("en-US", "$1.01 and £0.01", "one dollar and one cent and zero pounds and one penny"),
        ("pt-BR", "R$ 2,01", "dois reais e um centavo"),
        ("en-US", "$5 dollars", "five dollars"),
        ("en-US", "$5M dollars", "five million dollars"),
        ("en-US", "$2.50 dollars", "two dollars and fifty cents"),
        ("en-US", "$1990-2000", "one thousand nine hundred ninety to two thousand dollars"),
        ("en-US", "€1.5-2 million", "one point five to two million euros"),
        ("en-US", "$1.38-1.42 dollars", "one point three eight to one point four two dollars"),
        ("en-US", "$20 $15", "twenty dollars fifteen dollars"),
        ("de-DE", "3,50 € und 2,00 €", "drei Euro fünfzig und zwei Euro"),
        // Times.
        ("en-US", "10:05", "ten oh five"),
        ("en-US", "10:00", "ten o'clock"),
        ("en-US", "9:30-10:15", "nine thirty to ten fifteen"),
        ("en-US", "8-10:15", "eight o'clock to ten fifteen"),
        ("en-US", "2.30-3.45 pm", "two thirty to three forty-five pm"),
        ("en-US", "2.30-3.45 cm", "two point three zero to three point four five centimeters"),
        ("en-US", "5.30 - 6.30 pm", "five thirty - six thirty pm"),
        ("de-DE", "um 10:30 Uhr", "um zehn Uhr dreißig"),
        // Signs and units, letters and digits, readings of their own.
        ("en-US", "MP3 and B07", "MP three and B zero seven"),
        ("en-US", "after 9/11.", "after nine eleven."),
        ("de-DE", "(-7,03 %) und T-34", "(minus sieben Komma null drei Prozent) und T-vierunddreißig"),
        ("de-DE", "§ 5a", "Paragraf fünf a"),
        ("de-DE", "Ö3 und MP3", "Ö drei und MP drei"),
        ("de-DE", "3 zu 5", "drei zu fünf"),
        // Japanese: a numeral of kanji before a counter as digits, 末 as in 月末 but 中 alone, names.
        ("ja-JP", "3本", "三本"),
        ("ja-JP", "二〇一一年", "2011年"),
        ("ja-JP", "一月二十八日", "1月28日"),
        ("ja-JP", "100人中", "百人中"),
        ("ja-JP", "J1の", "ジェーワンの"),
        ("ja-JP", "B2Bの", "ビーツービーの"),
        ("ko-KR", "５·１８", "5·18"),
    ] {
        let r = readers.entry(tag).or_insert_with(|| G2P::load(tag).unwrap());
        let (got, want) = (r.ipa(text), r.ipa(written));
        if got != want {
            wrong.push(format!("{tag} {text:?}: {got:?}, want {want:?} ({written})"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Digits glued to letters after a point, a version, codes, an HTML tag name, an address, and what looks like a range.
#[test]
fn numbers_that_stay() {
    let r = G2P::load("en-US").unwrap();
    for s in [
        "2.17.1",
        "3:16-17",
        "9.30-12.30",
        "809,555-1234",
        "192,168,100-200",
        "06.28-07.04",
        "https://x.org/9/11/a-12",
        "www.x24.com/page/12-3/foo",
        "info24@x24.com",
        "<h1>",
        "<td width=\"12\">",
    ] {
        assert_eq!(r.ipa(s), s);
    }
    let ko = G2P::load("ko-KR").unwrap();
    for s in ["2018·5·18", "15·18의", "5·180의", "5·18%"] {
        assert!(!ko.ipa(s).contains(&ko.ipa("5·18")), "{s}");
    }
}

/// A number is one word of read with its counter or suffix, p 1 and no other readings. A model without a numbers
/// section leaves digits as written, with no word.
#[test]
fn a_number_is_one_word() {
    let (en, zh) = (G2P::load("en-US").unwrap(), G2P::load("zh-CN").unwrap());
    let ja = G2P::load("ja-JP").unwrap();
    let w = zh.read("他2024年来", 3).unwrap();
    assert_eq!((w[1].start, w[1].end, w[1].ipa()), (3, 10, "ə˞˥˩ liŋ˧˥ ə˞˥˩ sɨ˥˩ njɛn˧˥"));
    assert!(w[1].p == 1.0 && w[1].alternatives.is_empty());
    let w = en.read("In 1984 we", 3).unwrap();
    assert_eq!((w[1].start, w[1].end), (3, 7));
    assert_eq!(w[1].phones().iter().filter(|p| **p == " ").count(), 1);
    assert_eq!(words(&ja, "３日に"), [(0, 6, "mikka".into()), (6, 9, "ɲi".into())]);
    for s in ["3月末", "三億五千万人"] {
        assert_eq!(words(&ja, s).iter().map(|w| (w.0, w.1)).collect::<Vec<_>>(), [(0, s.len())], "{s}");
    }
    // Two or three days are no 23. The day of a date is no time per day, as 1日3回 is.
    assert_ne!(ja.ipa("二三日"), ja.ipa("23日"));
    assert!(ja.ipa("2月1日3回").contains("tsɯitatɕi") && !ja.ipa("1日3回").contains("tsɯitatɕi"));
    let without = with_section("de-DE", None);
    assert_eq!((without.ipa("1984"), without.read("1984", 3).unwrap().len()), ("1984".into(), 0));
}

/// The words of read cover the text in order, each byte once, and rebuild ipa, also beside text in NFD and full-width
/// digits.
#[test]
fn every_byte_is_given_once() {
    for (tag, s) in [
        ("en-US", "A\u{308} 1984 people, in 1984 A\u{308}, $5 and 3.14, the 3rd 0301234."),
        ("de-DE", "Im Jahr 1984 kamen 2,5 Mio. Euro am 3. Oktober um 10:30 Uhr, 5 %."),
        ("zh-CN", "他2024年有2个人，第2个，110路，３.１４，5%。"),
        ("ja-JP", "３日に3月の10分、2024年頃に3本，3.14\u{200b}日"),
        // A sign after the number that is not NFC in the text (é as e and U+0301).
        ("fr-FR", "le 20 fe\u{301}vrier, l’œil"),
        // A character after the number that NFC makes shorter.
        ("de-DE", "Sind es 10\u{37e} 20 oder 0\u{37e}"),
    ] {
        let r = G2P::load(tag).unwrap();
        let (mut rebuilt, mut at) = (String::new(), 0);
        for w in r.read(s, 3).unwrap() {
            assert!(at <= w.start && w.start < w.end && w.end <= s.len(), "{s:?}: {}-{} after {at}", w.start, w.end);
            rebuilt.push_str(&s[at..w.start]);
            rebuilt.push_str(w.ipa());
            at = w.end;
        }
        rebuilt.push_str(&s[at..]);
        assert_eq!(rebuilt.replace(' ', ""), r.ipa(s).replace(' ', ""), "{s:?}");
    }
}

/// A text of 1 MiB or more is read in pieces (text/mod.rs cuts), the number marks of the run keys cut to each piece,
/// and reads as its lines do.
#[test]
fn big_text_reads_as_its_lines() {
    for (tag, unit) in [("ja-JP", "３日に3月の10分、2024年頃に3本\n\n"), ("en-US", "In 1984 we had 1984 people.\n\n")]
    {
        let r = G2P::load(tag).unwrap();
        let n = (1 << 20) / unit.len() + 2;
        assert_eq!(r.ipa(&unit.repeat(n)), r.ipa(unit).repeat(n));
    }
}

/// A numeral read by the roman key has its own span, the ordinal point included. A model without the key leaves it as
/// written. A model without roman_numerals cannot have the key.
#[test]
fn roman_numerals() {
    let sec = |spell: &str| {
        serde_json::json!({
            "rules": "%c:\n0: null;\n1: eins;\n2: zwei;\n3: drei;\n4: =#,##0=;\n%o:\n0: nullte;\n1: erste;\n2: zweite;\n3: dritte;\n4: =#,##0=;\n",
            "cardinal": "%c",
            "roman": {
                "sets": {"NAME": "Karl", "WAR": "Weltkrieg", "THREE": "drei"},
                "endings": {"er": "{%o}"},
                "joins": [" und "],
                "dot": true,
                "rules": [
                    {"only": ["II"], "before": ["THREE"]},
                    {"before": ["NAME"], "sure": true, "say": spell},
                    {"after": ["WAR"], "say": "{%o}"},
                    {"say": "{}"}
                ]
            }
        })
    };
    let (r, plain) = (with_section("de-DE", Some(sec("der {%o}"))), with_section("de-DE", None));
    for (text, written) in [
        ("Karl III. kam", "Karl der dritte kam"),
        ("Karl I", "Karl der erste"),
        ("KARL III KAM", "Karl der dritte kam"),
        ("Karl II und III kam", "Karl der zweite und der dritte kam"),
        ("II. Weltkrieg", "zweite Weltkrieg"),
        ("Teil IIer und III", "Teil zweite und drei"),
        // These stay as written.
        ("drei II. V kam", "drei II. V kam"),
        ("II KAM", "II KAM"),
        ("https://x.org/III", "https://x.org/III"),
        ("A&II", "A&II"),
        ("IIII", "IIII"),
    ] {
        assert_eq!(r.ipa(text), plain.ipa(written), "{text} as {written}");
    }
    let spans: Vec<(usize, usize)> = words(&r, "Karl III. kam 3 mal").iter().map(|w| (w.0, w.1)).collect();
    assert_eq!(spans, [(0, 4), (5, 9), (10, 13), (14, 15), (16, 19)]);
}
