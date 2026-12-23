//! The number pass: each digit span of a text becomes number words before the reader reads it (text/mod.rs
//! Composed::numbered). The code is the same for every language. The rule sets (model/rbnf.rs), signs, cue words and
//! templates are data of the numbers section. Numbers::form lists the rules.

use crate::model::load::refuse;
use crate::model::rbnf::Rbnf;
use crate::model::runs::{Readings, Row};
use crate::stages::rewritten;
use crate::stages::roman::{Roman, RomanFile};
use crate::stages::scan::{addresses, first_word, is_letter, line_breaks, space};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

/// The numbers section of the model file. The keys are described at the fields of Numbers.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct NumbersFile {
    rules: String,
    cardinal: String,
    year: Option<String>,
    counted: Option<String>,
    ordinals: FxHashMap<String, String>,
    ordinal_before: FxHashMap<String, String>,
    digits: Vec<String>,
    decimal: String,
    group: String,
    space: Option<String>,
    years: Option<[u64; 2]>,
    year_needs_cue: bool,
    bare_years: Option<[u64; 2]>,
    fraction: usize,
    loose_three: bool,
    range_words: FxHashMap<String, String>,
    set_before: FxHashMap<String, String>,
    glued: usize,
    mixed: usize,
    named: Option<String>,
    glue: String,
    cues: Cues,
    after: FxHashMap<String, Vec<String>>,
    before: FxHashMap<String, Vec<String>>,
    time: Vec<String>,
    seconds: Option<String>,
    duration: Option<(String, Vec<String>)>,
    time_signs: Option<String>,
    dashes: String,
    range: Option<String>,
    score: Option<String>,
    open_signs: Option<String>,
    scales: FxHashMap<String, String>,
    tight: Vec<String>,
    one_after: Vec<String>,
    signs: FxHashMap<String, String>,
    dates: Vec<[String; 2]>,
    agree: FxHashMap<String, String>,
    cents: FxHashMap<String, String>,
    per: FxHashMap<String, String>,
    after_digit: FxHashMap<String, Vec<String>>,
    numerals: FxHashMap<String, u64>,
    fixed: FxHashMap<String, String>,
    codes: Vec<String>,
    pub roman: Option<RomanFile>,
}

/// The cue words: words before or after a number that decide how it is read.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Cues {
    year_after: Vec<String>,
    amount_before: Vec<String>,
    amount_after: Vec<String>,
    counters: Vec<String>,
    digits_before: Vec<String>,
    digits_after: Vec<String>,
    ordinal_nouns: Vec<String>,
    time_before: Vec<String>,
    time_after: Vec<String>,
    currency: Vec<String>,
}

/// A template: per slot the text before it and its rule set (None: that of the form), last the text after the last
/// slot.
pub type Template = Vec<(String, Option<usize>)>;

/// A decimal sign that groups digits where used once before 000 at the end (10,000 personas).
const LOOSE_GROUP: char = ',';
/// A group sign that is a decimal point where used once before other than three digits (1.51 %).
const LOOSE_DECIMAL: char = '.';
/// The least length of a plain number that reads digit by digit without a counter or an amount cue.
const LONG: usize = 7;
/// The signs of a score a:b.
const SCORE: [char; 2] = [':', '：'];
/// The signs inside a span besides the group and decimal signs: time, range, date and code.
const INNER: [char; 4] = [':', '-', '–', '/'];
/// The signs of minutes that are closing quotes too.
const QUOTES: [char; 3] = ['\'', '’', '′'];

/// Whether the last single quote of s opens a quotation (‘El Chavo del, not dall’), so the next one closes it.
fn quoted(s: &str) -> bool {
    s.rfind(|c| c == '‘' || QUOTES.contains(&c)).is_some_and(|i| {
        s[i..].starts_with('‘')
            || !s[..i].ends_with(char::is_alphanumeric) && s[i..].chars().nth(1).is_some_and(is_letter)
    })
}

/// A number: the integer, the fraction digits and whether it was written with group signs.
struct Value {
    int: u64,
    frac: Option<String>,
    grouped: bool,
}

impl Value {
    /// Whether a range from this number to y has no group signs and no fraction, or goes up.
    fn plain_or_up(&self, y: &Value) -> bool {
        let plain = |v: &Value| !v.grouped && v.frac.is_none();
        plain(self) && plain(y) || (self.int, &self.frac) < (y.int, &y.frac)
    }
}

/// The numbers section, loaded.
pub struct Numbers {
    rbnf: Rbnf,
    cardinal: usize,
    year: Option<usize>,
    counted: Option<usize>,
    /// Ordinal suffix to its rule set, longest first.
    ordinals: Vec<(String, usize)>,
    ordinal_before: FxHashMap<String, usize>,
    digits: Vec<String>,
    decimal: Vec<char>,
    group: Vec<char>,
    space: String,
    years: Option<[u64; 2]>,
    year_needs_cue: bool,
    /// Where years need a cue: the years that need none where no counter follows (as in Chang 2002).
    bare_years: Option<[u64; 2]>,
    /// Whether LOOSE_GROUP groups before any three digits (2,330 habitantes), not only before 000.
    loose_three: bool,
    /// Words between two numbers that make a range, longest first, each with the word it reads as (1991到1993).
    range_words: Vec<(String, String)>,
    /// A word right before a plain number to its rule set (아이오닉 5), longest first.
    set_before: Vec<(String, usize)>,
    /// The most digits of a number after a letter read as a cardinal (TF1); 0: such numbers stay as written.
    glued: usize,
    /// The most characters of a token of capitals and digits that is read part by part (B2B, 4K); 0: none is.
    mixed: usize,
    /// The rule set of a number in a name of letters and digits (J1, B2B), the cardinal by default.
    named: usize,
    glue: Vec<(char, char)>,
    cues: Cues,
    /// Sign after or before a number to its templates (other, then one), longest first.
    after: Vec<(String, Vec<Template>)>,
    before: Vec<(String, Vec<Template>)>,
    time: Vec<Template>,
    /// The template of a time with seconds.
    seconds: Option<Template>,
    /// The template of a time with seconds that is a duration, and the words after it that say so (2:03:47 Stunden).
    duration: Option<(Template, Vec<String>)>,
    /// The signs between hour and minutes. One that is also a group or decimal sign needs the word of the template or a
    /// time_before or time_after cue (15.30 Uhr, alle 20.30, 2.30 pm).
    time_signs: Vec<char>,
    /// Signs between two digits that read as "-" (ー in 1ー20).
    dashes: Vec<char>,
    /// The word between the numbers of a range a-b.
    range: Option<String>,
    /// The template of a score a:b that is no time (2:1) or a-b that does not go up (3-2).
    score: Option<Template>,
    /// The opening brackets and quotes that may stand before the sign of a number (-7,03 % in brackets).
    open: Vec<char>,
    /// Scale words that a sign before the number takes in, longest first, each with the text after it (" de").
    scales: Vec<(String, String)>,
    /// Signs after the number that must touch it (the s of 1960s).
    tight: Vec<String>,
    /// Words after which the sign of any number takes its template for one (a $50 bill).
    one_after: Vec<String>,
    /// A sign right before the number to its word (minus), longest first.
    signs: Vec<(String, String)>,
    /// Date shapes: the kinds of the parts (d, m, y, or D, M, Y with a leading zero), the signs between them, a sign
    /// the text must have after the span, and the template.
    dates: Vec<(Vec<char>, String, Option<char>, Template)>,
    /// A word after a plain number, or "-" and its ending, to the rule set of the number (None: look at the next word).
    agree: FxHashMap<String, Option<usize>>,
    /// A money sign to the template of its cents.
    cents: FxHashMap<String, Template>,
    /// The words of a slash after an amount of money and of the unit after it, longest unit first (€/kg).
    per: Vec<(String, String)>,
    /// After signs that a digit follows, to their templates (1日3回: per day), longest first.
    after_digit: Vec<(String, Vec<Template>)>,
    /// The numeral letters and their values (十五分, 二〇一一年).
    numerals: FxHashMap<char, u64>,
    /// Written numbers with a reading of their own, to its text (5·18), longest first.
    fixed: Vec<(String, String)>,
    /// The shapes of codes, the longest first.
    codes: Vec<Code>,
    roman: Option<Roman>,
    /// The counters without the wildcards. A unit of a run that is one joins the number before it (Composed::spans).
    pub counters: FxHashSet<String>,
    /// The rows of a text codec that start with an after sign, to the bytes of the sign and the rest of the reading.
    tails: FxHashMap<String, (usize, String)>,
}

/// Whether c is a digit of a number span: ASCII or full width.
pub fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}

/// The pairs of m by the length of their key, longest first, then by key.
pub fn longest_first<T>(m: impl IntoIterator<Item = (String, T)>) -> Vec<(String, T)> {
    let mut v: Vec<(String, T)> = m.into_iter().collect();
    v.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0.cmp(&b.0)));
    v
}

/// The words of a span: its bytes start..end in the text, which may take in signs around the digits.
type Words = (usize, usize, String);
/// What a rule of Numbers::form says: None where it does not apply, Some(None) where the span stays as written.
type Rule = Option<Option<Words>>;
/// A sign next to a number: its bytes with the whitespace between, its templates and its text.
type Sign<'a> = (usize, &'a [Template], &'a String);

/// A span of digits with the text around it, as the rules of Numbers::form read it.
struct Span<'a> {
    s: &'a str,
    /// The bytes a..b of the span in s. The text before byte from (an earlier span) is no cue.
    from: usize,
    a: usize,
    b: usize,
    /// The span with ASCII digits, and with - for a dash. plain: digits only.
    t: &'a str,
    plain: bool,
    before: &'a str,
    after: &'a str,
    letters: &'a Letters<'a>,
    /// The longest sign after the number (after_sign).
    unit: Option<Sign<'a>>,
    /// The longest scale word after the number: its bytes, itself and its text (scales).
    scale: Option<(usize, &'a str, &'a str)>,
    /// The longest sign before the number, or the one for a short scale sign and a currency name ($5M dollars).
    lead: Option<Sign<'a>>,
    /// The bytes of a currency name after the number and its scale word, where a sign stands before the number.
    currency: Option<usize>,
    /// The range word of the span, and the parts of a range with the word between them (1991到1993, 3～5人).
    word: Option<&'a String>,
    cut: Option<(&'a str, &'a str, &'a str)>,
    /// The digits and the signs of the span, and the date shape they fit, its last sign after the span (6.9.).
    parts: Vec<&'a str>,
    marks: String,
    date: Option<&'a (Vec<char>, String, Option<char>, Template)>,
}

impl Span<'_> {
    /// w, the words of a template that starts with head, without head where the text has it already (the 10 December).
    fn once(&self, head: &str, w: String) -> String {
        let said = || self.before.split_whitespace().next_back().filter(|_| self.before.ends_with(char::is_whitespace));
        match w.strip_prefix(head) {
            Some(rest) if !head.is_empty() && said().is_some_and(|s| s.eq_ignore_ascii_case(head.trim())) => {
                rest.into()
            }
            _ => w,
        }
    }

    /// Whether an item of left ends before the span or one of right starts after it.
    fn cue(&self, left: &[String], right: &[String]) -> bool {
        self.letters.ends(self.before, left).is_some() || self.letters.starts(self.after, right).is_some()
    }

    /// Whether a sign after the number, or a scale word with a sign before it, reads with the number.
    fn signed(&self) -> bool {
        self.unit.is_some() || self.lead.is_some() && self.scale.is_some()
    }
}

/// What the model says of the letters around a number.
struct Letters<'a> {
    /// The letters that may touch a number: those of the runs of the model and the glue characters of the section.
    glue: &'a dyn Fn(char) -> bool,
    /// The bytes of the first unit of the letters a text starts with (Runs::first_unit).
    first: &'a dyn Fn(&str) -> usize,
    /// Whether the model reads these letters, which may then stand before a number in its span (MP3, Ö3).
    named: &'a dyn Fn(&str) -> bool,
}

impl Letters<'_> {
    /// Whether c is a letter that may not touch a number.
    fn glued(&self, c: char) -> bool {
        is_letter(c) && !(self.glue)(c)
    }

    /// The bytes of the longest item of items at the start of after, one whitespace character first at most. An item
    /// matches as a whole word, unless it ends in a glue character or a sign (5%的). "*" matches any word, "*U" one that
    /// starts with a capital, both with length 0.
    fn starts(&self, after: &str, items: &[impl AsRef<str>]) -> Option<usize> {
        let sp = after.chars().next().filter(|&c| space(c)).map_or(0, char::len_utf8);
        let r = &after[sp..];
        let fits = |w: &str| match w {
            "*" => r.starts_with(is_letter),
            "*U" => r.starts_with(char::is_uppercase),
            _ => r.starts_with(w) && (!w.ends_with(|c| self.glued(c)) || !r[w.len()..].starts_with(|c| self.glued(c))),
        };
        items
            .iter()
            .map(AsRef::as_ref)
            .filter(|w| !w.is_empty() && fits(w))
            .map(|w| if w.starts_with('*') { 0 } else { sp + w.len() })
            .max()
    }

    /// The same for the end of before.
    fn ends(&self, before: &str, items: &[impl AsRef<str>]) -> Option<usize> {
        let sp = before.chars().next_back().filter(|&c| space(c)).map_or(0, char::len_utf8);
        let l = &before[..before.len() - sp];
        let fits = |w: &str| {
            l.strip_suffix(w).is_some_and(|h| !w.starts_with(|c| self.glued(c)) || !h.ends_with(|c| self.glued(c)))
        };
        items.iter().map(AsRef::as_ref).filter(|w| !w.is_empty() && fits(w)).map(|w| sp + w.len()).max()
    }
}

/// A code by its shape: the text before, the digits (# any digit) with the signs between them, and the text after.
struct Code {
    before: String,
    shape: Vec<char>,
    after: String,
}

impl Code {
    fn new(x: &str) -> Result<Code, String> {
        let spot = |c: char| c == '#' || is_digit(c);
        let (a, b) = x.find(spot).zip(x.rfind(spot)).ok_or(format!("model numbers code {x:?}: no digit"))?;
        Ok(Code { before: x[..a].into(), shape: x[a..=b].chars().collect(), after: x[b + 1..].into() })
    }

    /// The end of the code that starts at byte a of s, None if s has another shape there.
    fn end(&self, s: &str, a: usize) -> Option<usize> {
        let mut cs = s[a..].chars();
        let same = |&x: &char| cs.next().is_some_and(|c| if x == '#' { is_digit(c) } else { ascii(c) == x });
        let fits = s[..a].ends_with(&self.before) && self.shape.iter().all(same);
        let b = s.len() - cs.as_str().len();
        (fits && s[b..].starts_with(&self.after)).then_some(b)
    }
}

/// c, a digit as ASCII.
fn ascii(c: char) -> char {
    if is_digit(c) { char::from(b'0' + (c as u32 % 0x10) as u8) } else { c }
}

/// Whether the digits p have a leading zero.
fn zero(p: &str) -> bool {
    p.len() > 1 && p.starts_with('0')
}

impl Numbers {
    pub fn new(f: NumbersFile) -> Result<Numbers, String> {
        let mut rbnf = Rbnf::new(&f.rules)?;
        rbnf.whole = f.fraction;
        let set =
            |name: &str| rbnf.names.get(name).copied().ok_or_else(|| format!("model numbers: no rule set {name}"));
        let template = |t: &str| -> Result<Template, String> {
            let (mut out, mut rest) = (vec![], t);
            while let Some(i) = rest.find('{') {
                let j = i + rest[i..].find('}').ok_or_else(|| format!("model numbers template {t:?}: an open slot"))?;
                let slot = if j == i + 1 { None } else { Some(set(&rest[i + 1..j])?) };
                out.push((rest[..i].to_string(), slot));
                rest = &rest[j + 1..];
            }
            out.push((rest.to_string(), None));
            Ok(out)
        };
        let signs = |m: &FxHashMap<String, Vec<String>>| -> Result<Vec<(String, Vec<Template>)>, String> {
            let mut v = vec![];
            for (k, ts) in m {
                refuse(k.is_empty() || !(1..=2).contains(&ts.len()), || format!("model numbers sign {k:?}"))?;
                v.push((k.clone(), ts.iter().map(|t| template(t)).collect::<Result<_, _>>()?));
            }
            Ok(longest_first(v))
        };
        let sets = |m: &FxHashMap<String, String>| -> Result<FxHashMap<String, usize>, String> {
            m.iter().map(|(k, v)| Ok((k.clone(), set(v)?))).collect()
        };
        for k in f.range_words.keys() {
            refuse(k.is_empty() || k.contains(is_digit), || format!("model numbers range word {k:?}"))?;
        }
        refuse(!matches!(f.digits.len(), 0 | 10), || "model numbers digits: not 10 names".into())?;
        let (decimal, group): (Vec<char>, Vec<char>) = (f.decimal.chars().collect(), f.group.chars().collect());
        let bad = |c: &char| is_digit(*c) || INNER.contains(c) || decimal.contains(c) && group.contains(c);
        refuse(decimal.iter().chain(&group).any(bad), || {
            "model numbers: a decimal or group sign that is a digit, an inner sign, or both".into()
        })?;
        let mut numerals = FxHashMap::default();
        for (k, &v) in &f.numerals {
            let c: char = k.parse().map_err(|_| format!("model numbers numeral {k:?}: not one letter"))?;
            refuse(is_digit(c), || format!("model numbers numeral {k:?}: a digit"))?;
            numerals.insert(c, v);
        }
        let gc: Vec<char> = f.glue.chars().collect();
        let (mut glue, mut k) = (vec![], 0);
        while k < gc.len() {
            let range = gc.get(k + 1) == Some(&'-') && k + 2 < gc.len();
            glue.push((gc[k], gc[if range { k + 2 } else { k }]));
            k += if range { 3 } else { 1 };
        }
        refuse(f.fixed.iter().any(|x| !x.0.starts_with(is_digit) || x.1.is_empty()), || {
            "model numbers fixed: no digit first or no reading".into()
        })?;
        refuse(f.time.len() > 4, || "model numbers time: more than 4 templates".into())?;
        Ok(Numbers {
            cardinal: set(&f.cardinal)?,
            roman: f.roman.map(|r| Roman::new(r, &template)).transpose()?,
            year: f.year.as_deref().map(set).transpose()?,
            counted: f.counted.as_deref().map(set).transpose()?,
            ordinals: longest_first(sets(&f.ordinals)?),
            ordinal_before: sets(&f.ordinal_before)?,
            digits: f.digits,
            decimal,
            group,
            space: f.space.unwrap_or_else(|| " ".into()),
            years: f.years,
            year_needs_cue: f.year_needs_cue,
            bare_years: f.bare_years,
            loose_three: f.loose_three,
            range_words: longest_first(f.range_words),
            set_before: longest_first(sets(&f.set_before)?),
            glued: f.glued,
            mixed: f.mixed,
            named: set(f.named.as_deref().unwrap_or(&f.cardinal))?,
            glue,
            after: signs(&f.after)?,
            after_digit: signs(&f.after_digit)?,
            numerals,
            fixed: longest_first(f.fixed),
            codes: {
                let mut codes = f.codes.iter().map(|x| Code::new(x)).collect::<Result<Vec<_>, _>>()?;
                codes.sort_by_key(|x| std::cmp::Reverse(x.before.len() + x.shape.len() + x.after.len()));
                codes
            },
            before: signs(&f.before)?,
            time: f.time.iter().map(|t| template(t)).collect::<Result<_, _>>()?,
            seconds: f.seconds.as_deref().map(template).transpose()?,
            duration: f.duration.map(|(t, w)| Ok::<_, String>((template(&t)?, w))).transpose()?,
            time_signs: f.time_signs.as_deref().unwrap_or(":").chars().collect(),
            dashes: f.dashes.chars().collect(),
            range: f.range,
            score: f.score.as_deref().map(template).transpose()?,
            open: f.open_signs.as_deref().unwrap_or("([{«‹„“‚‘\"'（「【").chars().collect(),
            scales: longest_first(f.scales),
            tight: f.tight,
            one_after: f.one_after,
            signs: longest_first(f.signs),
            dates: f
                .dates
                .iter()
                .map(|[shape, t]| {
                    let part = |c: &char| "dmyDMY".contains(*c);
                    let kinds: Vec<char> = shape.chars().filter(part).collect();
                    let mut signs: String = shape.chars().filter(|c| !part(c)).collect();
                    let tail = if shape.ends_with(&kinds[..]) { None } else { signs.pop() };
                    Ok((kinds, signs, tail, template(t)?))
                })
                .collect::<Result<_, String>>()?,
            agree: f
                .agree
                .iter()
                .map(|(k, v)| Ok((k.clone(), if v.is_empty() { None } else { Some(set(v)?) })))
                .collect::<Result<_, String>>()?,
            per: longest_first(f.per),
            cents: f.cents.iter().map(|(k, t)| Ok((k.clone(), template(t)?))).collect::<Result<_, String>>()?,
            counters: f.cues.counters.iter().filter(|w| !w.starts_with('*')).cloned().collect(),
            cues: f.cues,
            rbnf,
            tails: FxHashMap::default(),
        })
    }

    /// The tails of the rows of a run model of the text codec: a row that starts with its longest after sign k, to k
    /// and the rest of its first reading after that of k (月末 ゲツマツ: 月 and マツ).
    pub fn add_tails(&mut self, rows: &FxHashMap<Box<str>, Row>) {
        let text = |w: &str| match rows.get(w).map(|r| &r.readings) {
            Some(Readings::Text(v)) => Some(v),
            _ => None,
        };
        let keys: FxHashSet<&str> = self.after.iter().map(|x| x.0.as_str()).collect();
        let mut tails = FxHashMap::default();
        for (w, r) in rows {
            let Some(k) = w.char_indices().skip(1).map(|x| &w[..x.0]).filter(|k| keys.contains(k)).last() else {
                continue;
            };
            let (Some(ks), Readings::Text(rs)) = (text(k), &r.readings) else { continue };
            let starts = |x: &str| ks.iter().find(|p| x.len() > p.len() && x.starts_with(&***p)).map(|p| p.len());
            if let Some(t) = rs.iter().filter(|x| !x.contains(' ')).find_map(|x| Some(&x[starts(x)?..])) {
                tails.insert(w.to_string(), (k.len(), t.to_string()));
            }
        }
        self.tails = tails;
    }

    /// After the after sign of bytes k at the start of rest: the bytes and reading of the rest of a row of tails, where
    /// the split of rest starts with that row (3月末: 末 マツ, not 人中 in 100人中).
    fn tail(&self, k: usize, rest: &str, letters: &Letters) -> Option<(usize, &str)> {
        if self.tails.is_empty() {
            return None;
        }
        let u = (letters.first)(rest);
        let (c, t) = self.tails.get(&rest[..u])?;
        (u > k && *c == k).then(|| (u - k, t.as_str()))
    }

    /// s with its Roman numerals written out by the roman key (roman.rs Roman::rewrite), None if it has none that read.
    pub fn romans(&self, s: &str, value: &dyn Fn(&str) -> Option<u32>) -> Option<(String, Vec<[usize; 4]>)> {
        self.roman.as_ref()?.rewrite(s, value, &|r| self.money(r), &|t, n| self.fill(t, &[n.into()]))
    }

    /// Whether s starts with a sign that is no word and stands before a number ($, not US$).
    fn money(&self, s: &str) -> bool {
        s.starts_with(|c: char| !c.is_alphanumeric()) && self.before.iter().any(|(k, _)| s.starts_with(k.as_str()))
    }

    /// s with each number span written out, and per span its bytes in s and in the new text, None if s has none. run
    /// tells the letters that glue to a number, first gives the bytes of the first unit of a text, named tells the
    /// letters that read before a number (MP3). Runs of numeral letters are written as digits first. One that no span
    /// then holds stays as written.
    pub fn rewrite(
        &self,
        s: &str,
        run: &dyn Fn(char) -> bool,
        first: &dyn Fn(&str) -> usize,
        named: &dyn Fn(&str) -> bool,
    ) -> Option<(String, Vec<[usize; 4]>)> {
        if !s.chars().any(|c| is_digit(c) || self.numerals.contains_key(&c)) {
            return None;
        }
        let glue = |c: char| run(c) || self.glue.iter().any(|&(a, b)| (a..=b).contains(&c));
        let letters = &Letters { glue: &glue, first, named };
        let mut runs = if self.numerals.is_empty() { vec![] } else { self.numeral_runs(s, letters) };
        loop {
            // the text with the runs as digits, and per run its bytes in s and in that text
            let (t, at) = rewritten(s, &runs);
            let (out, spans) = self.digit_pass(&t, letters)?;
            // The spans that overlap a run must hold all of it, one after the other (3億 and 5000万円 of 三億五千万円).
            let held = |x: &[usize; 4]| {
                let ys: Vec<&[usize; 4]> = spans.iter().filter(|y| y[0] < x[3] && y[1] > x[2]).collect();
                ys.first().is_some_and(|y| y[0] <= x[2])
                    && ys.last().is_some_and(|y| x[3] <= y[1])
                    && ys.windows(2).all(|w| w[0][1] == w[1][0])
            };
            if !at.iter().all(held) {
                runs = runs.into_iter().zip(&at).filter(|x| held(x.1)).map(|x| x.0).collect();
                continue;
            }
            if at.is_empty() {
                return Some((out, spans));
            }
            // The spans of one run merge into one, and their bytes in t map to s.
            let run_of = |y: &[usize; 4]| at.iter().position(|x| y[0] < x[3] && y[1] > x[2]);
            let mut merged: Vec<[usize; 4]> = vec![];
            for y in spans {
                match merged.last_mut() {
                    Some(m) if run_of(&y).is_some() && run_of(&y) == run_of(m) => (m[1], m[3]) = (y[1], y[3]),
                    _ => merged.push(y),
                }
            }
            let back = |p: usize| match at.partition_point(|x| x[2] <= p).checked_sub(1) {
                Some(k) if p == at[k][2] => at[k][0],
                Some(k) => at[k][1] + p.saturating_sub(at[k][3]),
                None => p,
            };
            return Some((out, merged.into_iter().map(|y| [back(y[0]), back(y[1]), y[2], y[3]]).collect()));
        }
    }

    /// The digits that a run of numeral letters writes, with multipliers of 10000 and more kept (三億五千万 3億5000万). None
    /// where the run is no number: 二三日, 七五三, multipliers out of order (百千), a zero among multipliers.
    fn numeral(&self, run: &str) -> Option<String> {
        let vs: Vec<(char, u64)> = run.chars().map(|c| (c, self.numerals[&c])).collect();
        if vs.iter().all(|x| x.1 < 10) {
            let zero = vs.iter().any(|x| x.1 == 0) && vs[0].1 != 0;
            return (vs.len() == 1 || zero).then(|| vs.iter().map(|x| x.1.to_string()).collect());
        }
        let (mut out, mut sec, mut digit, mut small, mut big) = (String::new(), 0u64, None, 10000, None);
        for (c, v) in vs {
            if v < 10 {
                if digit.is_some() || v == 0 {
                    return None;
                }
                digit = Some(v);
            } else if v < 10000 {
                if v >= small {
                    return None;
                }
                sec = sec.checked_add(digit.unwrap_or(1).checked_mul(v)?)?;
                (small, digit) = (v, None);
            } else {
                sec += digit.unwrap_or(0);
                if sec == 0 || big.is_some_and(|x| v >= x) {
                    return None;
                }
                out.push_str(&sec.to_string());
                out.push(c);
                (sec, digit, small, big) = (0, None, 10000, Some(v));
            }
        }
        sec += digit.unwrap_or(0);
        if sec > 0 {
            out.push_str(&sec.to_string());
        }
        Some(out)
    }

    /// The runs of numeral letters of s that read as their digits: bytes and digits. A run is a number (numeral) with
    /// no digit beside it and an after sign behind it. It has two or more letters and no unit of the split covers it
    /// and the sign (十六夜 stays), or another such run follows the sign (一月 of 一月二十八日).
    fn numeral_runs(&self, s: &str, letters: &Letters) -> Vec<(usize, usize, String)> {
        let mut found = vec![];
        let mut i = 0;
        while let Some(at) = s[i..].find(|c| self.numerals.contains_key(&c)) {
            let a = i + at;
            let b = s[a..].find(|c| !self.numerals.contains_key(&c)).map_or(s.len(), |k| a + k);
            i = b;
            let near = s[..a].ends_with(is_digit) || s[b..].starts_with(is_digit);
            let Some(d) = self.numeral(&s[a..b]).filter(|_| !near) else { continue };
            if let Some(n) = self.after.iter().find_map(|(k, _)| self.after_sign(&s[b..], k, letters)) {
                found.push((a, b, d, n));
            }
        }
        let mut out: Vec<(usize, usize, String)> = vec![];
        for (a, b, d, n) in found.into_iter().rev() {
            let reads = match s[a..b].chars().nth(1) {
                None => out.last().is_some_and(|x| x.0 == b + n),
                Some(_) => (letters.first)(&s[a..]) < b - a + n,
            };
            if reads {
                out.push((a, b, d));
            }
        }
        out.reverse();
        out
    }

    /// The digit spans of s written out (rewrite), None if it has none.
    fn digit_pass(&self, s: &str, letters: &Letters) -> Option<(String, Vec<[usize; 4]>)> {
        if !s.chars().any(is_digit) {
            return None;
        }
        let (mut edits, mut last, mut i): (Vec<(usize, usize, String)>, usize, usize) = (vec![], 0, 0);
        // Whether the last span is a range of two written numbers, which a third one does not join (5%-6%-7%).
        let mut paired = false;
        let mut kept = addresses(s, letters.glue).into_iter().peekable();
        while let Some(at) = s[i..].find(is_digit) {
            let a = i + at;
            // The numbers of an address or a tag stay as written (https://x.org/24/7, <h1>).
            while let Some(x) = kept.next_if(|x| x.1 <= a) {
                last = last.max(x.1);
            }
            if let Some(x) = kept.next_if(|x| x.0 <= a) {
                (last, i) = (x.1, x.1);
                continue;
            }
            let code = self.codes.iter().find_map(|x| self.code_span(x, s, a, letters));
            i = code.map_or_else(|| self.span_end(s, a), |x| x.1);
            let words = match code {
                Some((c, b)) => self.names(&s[a..b]).map(|w| (c, b, w)),
                None => self.form(s, [last, a, i], letters),
            };
            let Some((a, b, w)) = words.filter(|x| x.0 >= last && !x.2.is_empty()) else {
                continue;
            };
            let (b, w) = match self.per_unit(s, a, b) {
                Some((n, per)) => (b + n, w + &per),
                None => (b, w),
            };
            // A sign before the number (minus) with a space, an opening bracket or nothing before it.
            let lead = self.signs.iter().find(|(k, _)| {
                s[..a].strip_suffix(k.as_str()).is_some_and(|h| {
                    h.len() >= last && h.chars().next_back().is_none_or(|c| c.is_whitespace() || self.open.contains(&c))
                })
            });
            let (a, w) = match lead {
                Some((k, word)) => (a - k.len(), format!("{word}{}{w}", if self.space.is_empty() { "" } else { " " })),
                None => (a, w),
            };
            // The words of a sign after a letter stand apart from it (HK$5).
            let apart = !self.space.is_empty() && s[last..a].ends_with(is_letter) && !s[a..].starts_with(is_digit);
            let w = if apart { format!(" {w}") } else { w };
            // A number after a single hyphen or dash is the end of a range ($20-$30, 1980s-1990s), one span with the
            // number before it. So is one after a unit of one or two letters and a dash of the section (9시~18시). A name
            // ends only a range that starts with one (A1-A3, not 5-HT1A).
            let mut gap = s[last..a].chars();
            let dash = gap.next_back().filter(|c| matches!(c, '-' | '–') || self.dashes.contains(c));
            let unit = gap.as_str();
            let name = |i: usize| s[i..].starts_with(char::is_alphabetic);
            let joined = !paired
                && (!name(a) || edits.last().is_some_and(|x| name(x.0)))
                && dash.is_some_and(|c| {
                    unit.is_empty()
                        || self.dashes.contains(&c) && unit.chars().count() <= 2 && unit.chars().all(letters.glue)
                });
            if let (true, Some(between), Some(x)) = (joined, &self.range, edits.last_mut()) {
                x.2.push_str(unit);
                x.2.push_str(between);
                x.2.push_str(&w);
                x.1 = b;
                (last, i, paired) = (b, b, true);
                continue;
            }
            // A number that touches the one before it is one span with it (7'47, $5$6, 7월12일).
            match edits.last_mut().filter(|x| x.1 == a && (!self.space.is_empty() || x.2.ends_with(' '))) {
                Some(x) => {
                    x.2.push_str(if x.2.ends_with(' ') { "" } else { " " });
                    x.2.push_str(&w);
                    x.1 = b;
                }
                None => edits.push((a, b, w)),
            }
            (last, i, paired) = (b, b, false);
        }
        (!edits.is_empty()).then(|| rewritten(s, &edits))
    }

    /// The words of a slash and a unit after the money s[a..b], with their length ($50/month, 5 €/kg).
    fn per_unit(&self, s: &str, a: usize, b: usize) -> Option<(usize, String)> {
        let r = s[b..].strip_prefix('/').filter(|_| self.cents.keys().any(|k| s[a..b].contains(k.as_str())))?;
        let word = &r[..r.find(|c: char| !c.is_alphabetic()).unwrap_or(r.len())];
        let ends = |k: &str| r.strip_prefix(k).is_some_and(|r| !r.starts_with(char::is_alphanumeric));
        let (k, w) = self.per.iter().find(|(k, _)| if k.is_empty() { !word.is_empty() } else { ends(k) })?;
        // A further amount after the word is no unit (R$ 100/US$ 20).
        let price = r[word.len()..].starts_with(is_digit) || self.money(&r[word.len()..]);
        if k.is_empty() && price {
            return None;
        }
        Some(if k.is_empty() { (1 + word.len(), format!("{w}{word}")) } else { (1 + k.len(), w.clone()) })
    }

    /// The span of code x whose digits start at byte a of s, with a bracket before them ("(212) 555-0123"), where no
    /// further number, letter or unit touches it.
    fn code_span(&self, x: &Code, s: &str, a: usize, letters: &Letters) -> Option<(usize, usize)> {
        let b = x.end(s, a)?;
        let (head, rest) = (&s[..a - x.before.len()], &s[b..]);
        let sign = |c: char| !is_letter(c) && (!c.is_whitespace() || space(c) && x.shape.contains(&' '));
        let number = |cs: &mut dyn Iterator<Item = char>| {
            let c = cs.next();
            c.is_some_and(is_digit) || c.is_some_and(sign) && cs.next().is_some_and(is_digit)
        };
        let unit = || {
            [&self.cues.amount_after, &self.cues.currency].iter().any(|y| letters.starts(rest, y).is_some())
                || self.after.iter().any(|(k, _)| self.after_sign(rest, k, letters).is_some())
        };
        let apart = x.after.is_empty() && (rest.starts_with(|c| letters.glued(c)) || unit());
        let joined = x.before.is_empty() && head.ends_with(|c| letters.glued(c));
        let money = self.before.iter().any(|(k, _)| !k.ends_with(is_letter) && head.ends_with(k.as_str()));
        (!apart && !joined && !money && !number(&mut head.chars().rev()) && !number(&mut rest.chars()))
            .then(|| (if x.before == "(" { head.len() } else { a }, b))
    }

    /// The end of the span of digits that starts at byte a of s: digits joined by single signs or a range word. A group
    /// sign that is whitespace or a unit too joins exactly three digits (1 000, 3'500, not 7'47), or three or four
    /// after a first part with a leading zero (020 7946 0958).
    fn span_end(&self, s: &str, a: usize) -> usize {
        let digits = |i: usize| s[i..].find(|c: char| !is_digit(c)).map_or(s.len(), |k| i + k);
        let mut b = digits(a);
        let count = |x: usize, y: usize| s[x..y].chars().count();
        let (zero, mut fits) = (count(a, b) > 1 && s[a..].starts_with(['0', '０']), count(a, b) <= 3);
        loop {
            let word = self.range_words.iter().find(|(k, _)| s[b..].starts_with(k.as_str())).map(|x| x.0.len());
            let Some(x) = s[b..].chars().next() else { return b };
            let n = word.unwrap_or(x.len_utf8());
            let sign = word.is_some()
                || self.group.contains(&x)
                || self.decimal.contains(&x)
                || INNER.contains(&x)
                || self.time_signs.contains(&x)
                || self.dashes.contains(&x);
            if !sign || !s[b + n..].starts_with(is_digit) {
                return b;
            }
            let e = digits(b + n);
            let unit = self.group.contains(&x) && self.after.iter().any(|(k, _)| k.chars().eq([x]));
            if word.is_none() && (x.is_whitespace() || unit) {
                let k = count(b + n, e);
                // The groups end the number: with more digits after them they are a phone number (449 805 4575).
                let more =
                    s[e..].strip_prefix(x).is_some_and(|r| r.chars().take(4).filter(|&c| is_digit(c)).count() > 3);
                if !(k == 3 && fits && !more || zero && (3..=4).contains(&k)) {
                    return b;
                }
            } else {
                fits = count(b + n, e) <= 3;
            }
            b = e;
        }
    }

    /// The words of the span a..b of s, at = [from, a, b], by the first rule below that applies, None where it stays as
    /// written. The text before byte from (an earlier span) is no cue.
    fn form(&self, s: &str, [from, a, b]: [usize; 3], letters: &Letters) -> Option<Words> {
        let fold = |c: char| if c == '–' || self.dashes.contains(&c) { '-' } else { ascii(c) };
        let t: &str = &s[a..b].chars().map(fold).collect::<String>();
        let (before, after) = (&s[from..a], &s[b..]);
        let scale = self.scales.iter().find_map(|(w, j)| Some((letters.starts(after, &[w])?, &w[..], &j[..])));
        let mut lead = self.before.iter().find_map(|(k, x)| Some((letters.ends(before, &[k])?, &x[..], k)));
        let currency = lead.and_then(|_| letters.starts(&after[scale.map_or(0, |x| x.0)..], &self.cues.currency));
        let short = scale.is_some_and(|x| x.2.starts_with('='));
        let bare;
        if let Some((n, x, k)) = lead.filter(|_| short && currency.is_some()) {
            bare = [vec![(String::new(), x[0][0].1), (String::new(), None)]];
            lead = Some((n, &bare, k));
        }
        let word = self.range_words.iter().find_map(|(k, x)| Some((t.find(k.as_str()).filter(|&i| i > 0)?, k, x)));
        let parts: Vec<&str> = t.split(|c: char| !c.is_ascii_digit()).collect();
        let marks: String = t.chars().filter(|c| !c.is_ascii_digit()).collect();
        let date = self.dates.iter().find(|(kinds, signs, tail, _)| {
            let fits = |(k, p): (&char, &&str)| {
                matches!(
                    (k.to_ascii_lowercase(), p.len(), p.parse::<u64>()),
                    ('d', 1..=2, Ok(1..=31)) | ('m', 1..=2, Ok(1..=12)) | ('y', 2 | 4, Ok(_))
                ) && (k.is_ascii_lowercase() || p.starts_with('0'))
            };
            // A day and a month alone are a date only where the day is no month (27/7, not the fraction 9/10).
            let bare = tail.is_none() && kinds[..] == ['d', 'm'];
            *signs == marks
                && kinds.len() == parts.len()
                && kinds.iter().zip(&parts).all(fits)
                && !(bare && parts[0].parse().is_ok_and(|d: u32| d <= 12))
                && tail.is_none_or(|c| after.starts_with(c))
        });
        let x = Span {
            s,
            from,
            a,
            b,
            t,
            plain: marks.is_empty(),
            before,
            after,
            letters,
            unit: self.after.iter().find_map(|(k, x)| {
                let n = self.after_sign(after, k, letters)?;
                (!(k.starts_with(QUOTES) && quoted(before))).then_some((n, &x[..], k))
            }),
            scale,
            lead,
            currency,
            word: word.map(|x| x.1),
            cut: match word {
                Some((i, k, x)) => Some((&t[..i], &t[i + k.len()..], x)),
                None => t.split_once('-').zip(self.range.as_deref()).map(|((p, q), x)| (p, q, x)),
            },
            parts,
            marks,
            date,
        };
        let rules = [
            Numbers::fixed,
            Numbers::mixed,
            Numbers::after_letter,
            Numbers::ordinal,
            Numbers::named_money,
            Numbers::before_letter,
            Numbers::time,
            Numbers::seconds,
            Numbers::date,
            Numbers::code,
            Numbers::score,
            Numbers::chain,
            Numbers::span_range,
        ];
        rules.iter().find_map(|rule| rule(self, &x)).unwrap_or_else(|| self.amount(&x))
    }

    /// A number with a reading of its own (5·18), where no letter, further number or sign touches it (not 4·3%).
    fn fixed(&self, x: &Span) -> Rule {
        let text = &x.s[x.a..];
        let (n, w) = self.fixed.iter().find_map(|(k, w)| {
            let mut cs = text.chars();
            let same = k.chars().all(|x| cs.next().is_some_and(|c| c == x || ascii(c) == x));
            same.then_some((text.len() - cs.as_str().len() - (k.len() - k.trim_end().len()), w))
        })?;
        let (mut l, r) = (x.s[..x.a].chars().rev(), &text[n..]);
        let left = l.next().is_none_or(|c| {
            !is_digit(c) && !x.letters.glued(c) && (c.is_alphanumeric() || !l.next().is_some_and(is_digit))
        });
        let mut cs = r.chars();
        let other = |(k, x): &(String, Vec<Template>)| x[0].last().is_some_and(|y| y.0 != *k);
        let right = cs.next().is_none_or(|c| {
            !is_digit(c)
                && !x.letters.glued(c)
                && (c.is_whitespace()
                    || (c.is_alphanumeric() || !cs.next().is_some_and(is_digit))
                        && !self.after.iter().any(|y| other(y) && self.after_sign(r, &y.0, x.letters).is_some()))
        });
        (left && right).then(|| Some((x.a, x.a + n, w.clone())))
    }

    /// The words of the digits t in a name of letters and digits, digit by digit with a leading zero.
    fn in_name(&self, t: &str) -> Option<String> {
        if zero(t) { self.names(t) } else { self.int(self.named, t) }
    }

    /// A short token of capitals and digits with a letter after a number (B2B, 4K): its letters and numbers one by one,
    /// joined by a hyphen so that a letter reads by its name. A number is a cardinal, digit by digit with a leading
    /// zero. Not a number with its sign (5G, 12V) or its ordinal suffix (13TH).
    fn mixed(&self, x: &Span) -> Rule {
        let part = |c: char| is_digit(c) || x.letters.glued(c);
        // One character past the limit is enough to see that the token is too long.
        let size = |cs: &mut dyn Iterator<Item = char>| -> usize {
            cs.take(self.mixed + 1).take_while(|&c| part(c)).map(char::len_utf8).sum()
        };
        let a = x.a - size(&mut x.before.chars().rev());
        let b = x.b + size(&mut x.after.chars());
        let token = &x.s[a..b];
        let letter = |c: char| c.is_uppercase() && (x.letters.named)(c.encode_utf8(&mut [0; 4]));
        if !x.plain
            || b == x.b
            || a == x.a && (x.signed() || self.ordinal(x).is_some())
            || token.chars().count() > self.mixed
            || !token.chars().all(|c| c.is_ascii_digit() || letter(c))
        {
            return None;
        }
        if self.space.is_empty() {
            return Some(self.in_name(x.t).map(|w| (x.a, x.b, w)));
        }
        let mut words: Vec<String> = vec![];
        let mut rest = token;
        while let Some(c) = rest.chars().next() {
            let end = rest.find(|d| is_digit(d) != is_digit(c)).unwrap_or(rest.len());
            let (one, tail) = rest.split_at(end);
            words.push(if is_digit(c) { self.in_name(one)? } else { one.to_owned() });
            rest = tail;
        }
        Some(Some((a, b, words.join("-"))))
    }

    /// A short number after a letter (TF1) is a cardinal if the section says so and no other letter follows it, digit
    /// by digit with a leading zero (S04). Else it stays as written. Where the words take a space the span takes in the
    /// letters, which the model must read (MP3, not XIV2), so read and ipa agree.
    fn after_letter(&self, x: &Span) -> Rule {
        let glued = |c| x.letters.glued(c);
        if !x.before.ends_with(glued) {
            return None;
        }
        let head = x.before.trim_end_matches(|c| glued(c) && !is_digit(c));
        let named = &x.before[head.len()..];
        let apart = !self.space.is_empty();
        if !x.plain
            || x.t.len() > self.glued
            || x.after.starts_with(glued)
            || apart && (head.ends_with(is_digit) || !(x.letters.named)(named))
        {
            return Some(None);
        }
        Some(
            self.in_name(x.t)
                .map(|w| if apart { (x.a - named.len(), x.b, format!("{named} {w}")) } else { (x.a, x.b, w) }),
        )
    }

    /// An ordinal suffix after plain digits: one of the section, or "." before a lower-case word, an ordinal noun, or
    /// any word after one of ordinal_before (im 1. Wiener). Not where a longer after sign starts there (25 º C).
    fn ordinal(&self, x: &Span) -> Rule {
        // At the end of a line the "." ends the sentence too and stays (am 17.).
        if x.plain
            && self.ordinals.iter().any(|(k, _)| k == ".")
            && x.after
                .strip_prefix('.')
                .is_some_and(|r| r.trim_start_matches(space).chars().next().is_none_or(|c| line_breaks(c, false) > 0))
            && let Some(set) = self.ordinal_cue(x.before, "")
        {
            return Some(self.int(set, x.t).map(|w| (x.a, x.b, w)));
        }
        let (k, set) = self.ordinals.iter().filter(|_| x.plain).find(|(k, _)| {
            let Some(rest) = x.after.strip_prefix(k.as_str()) else { return false };
            if k != "." {
                // A suffix apart from the number is no part of a longer word (3 e-mails).
                let word = rest.strip_prefix(['-', '‐', '’', '\'']).filter(|_| k.starts_with(char::is_whitespace));
                return !word.unwrap_or(rest).starts_with(is_letter);
            }
            let word = rest.strip_prefix(space).unwrap_or("");
            word.starts_with(char::is_lowercase)
                || word.starts_with(is_letter) && self.ordinal_cue(x.before, word).is_some()
                || x.letters.starts(word, &self.cues.ordinal_nouns).is_some()
        })?;
        let set = self.ordinal_cue(x.before, &x.after[k.len()..]).unwrap_or(*set);
        let longer = x.unit.is_some_and(|u| u.0 > k.len());
        (!longer).then(|| Some((x.a, x.b + k.len(), self.int(set, x.t)?)))
    }

    /// A sign before the number adds no word where the text names the currency itself ($5 millones de dólares). $5M
    /// dollars is left to form, and an amount with cents to amount ($2.50 dollars).
    fn named_money(&self, x: &Span) -> Rule {
        let (n, _, k) = x.lead.filter(|_| x.currency.is_some())?;
        let kept = match x.scale {
            Some((_, _, j)) => j.starts_with('='),
            None => self.cents.contains_key(k) && self.value(x.t).and_then(|v| v.frac).is_some_and(|f| f.len() == 2),
        };
        (!kept).then(|| self.form(x.s, [x.a, x.a, x.b], x.letters).map(|(_, e, w)| (x.a - n, e, w)))
    }

    /// A letter after the number: as written (80.1.b), unless a sign of the section starts there (12km) or a scale word
    /// where a sign stands before the number ($90K).
    fn before_letter(&self, x: &Span) -> Rule {
        let glued = |c| x.letters.glued(c);
        let point = x.after.strip_prefix('.').is_some_and(|r| r.starts_with(glued));
        (point || x.after.starts_with(glued) && !x.signed()).then_some(None)
    }

    /// A time as its hour and minutes, or a range of two, of which one may be the hour alone (9:30-10:15, 8-12.30 Uhr).
    fn time(&self, x: &Span) -> Rule {
        let (letters, before, after) = (x.letters, x.before, x.after);
        let clock = |t: &str| {
            let (h, m) = t.split_once(&self.time_signs[..])?;
            match (h.parse(), m.parse(), m.len()) {
                (Ok(h @ 0..24), Ok(m @ 0..60), 2) | (Ok(h @ 24), Ok(m @ 0), 2) => Some((h, m)),
                _ => None,
            }
        };
        let hour = |t: &str| t.parse::<u64>().ok().filter(|&h| h <= 24 && x.word.is_none()).map(|h| (h, 0));
        let times = clock(x.t).map(|x| (x, None)).or_else(|| {
            let (p, q, word) = x.cut?;
            let (from, to) = (clock(p), clock(q));
            (from.is_some() || to.is_some()).then_some(())?;
            Some((to.or_else(|| hour(q))?, Some((from.or_else(|| hour(p))?, word))))
        });
        let (last, range) = times.filter(|_| !self.time.is_empty())?;
        let timed = |after: &str| letters.starts(after, &self.cues.time_after).is_some();
        let hour_word = timed(after);
        // A third template is for the hour before a time word (two o'clock, two pm). The third and fourth of four are
        // for one o'clock (uma hora, duas horas).
        let tpl = |(h, m): (u64, u64)| {
            if m == 0 && hour_word && self.time.len() == 3 {
                return &self.time[2];
            }
            let one = if h == 1 && self.time.len() == 4 { 2 } else { 0 };
            &self.time[one + usize::from(m == 0 && self.time.len() > 1)]
        };
        let say = |x: (u64, u64)| self.fill(tpl(x), &[x.0, x.1]);
        // The word of the whole hour, where the text has it after the number too (10:30 Uhr).
        let named = |x: (u64, u64), after: &str| {
            let w = tpl((x.0, 0)).get(1).map_or("", |x| x.0.trim());
            letters.starts(after, &[w])
        };
        let n = named(last, after);
        // A sign that touches the time or is a time word adds its text after the number (10:30am). A unit adds nothing,
        // as the time names its hour (18:15 h).
        let sign =
            self.after.iter().filter(|_| hour_word || after.starts_with(|c| letters.glued(c))).find_map(|(k, x)| {
                let said = &x[0].last().filter(|y| !y.0.is_empty())?.0;
                Some((self.after_sign(after, k, letters)?, if x.len() > 1 { "" } else { &said[..] }))
            });
        let cue = || letters.ends(before, &self.cues.time_before).is_some() || hour_word;
        // The end of a range with spaces or in words names the hour for both (17.30 - 18.15 Uhr, 9.30 bis 10.15 Uhr).
        let later = || {
            let r = after.trim_start_matches(' ');
            let to = self.range.as_ref().and_then(|x| r.strip_prefix(x.trim()));
            let r = r.strip_prefix(['-', '–']).or(to)?.trim_start_matches(' ');
            let e = r.starts_with(is_digit).then(|| self.span_end(r, 0))?;
            let x = clock(&r[..e]).or_else(|| hour(&r[..e]))?;
            (named(x, &r[e..]).is_some() || timed(&r[e..])).then_some(())
        };
        // A sign such as : makes a time by itself. A group sign (15.30) needs the word or a cue, and no money or date
        // beside it. So does an hour alone at the end (9:30-12 Uhr, not John 3:16-17).
        let number_sign =
            x.t.contains(|c| self.time_signs.contains(&c) && (self.group.contains(&c) || self.decimal.contains(&c)));
        let alone = range.is_some() && x.cut.is_some_and(|x| clock(x.1).is_none());
        let sure = n.is_some()
            || cue() && !(number_sign && (x.date.is_some_and(|x| x.2.is_some()) || !hour_word && x.signed()))
            || alone && !number_sign && sign.is_some()
            || number_sign && range.is_none() && later().is_some();
        if !number_sign && !alone || sure && !(number_sign && x.lead.is_some()) {
            let w = match range {
                Some((from, word)) => say(from).zip(say(last)).map(|(p, q)| format!("{p}{word}{q}")),
                None => say(last),
            };
            let (n, tail) = n.map(|n| (n, "")).or(sign).unwrap_or((0, ""));
            return Some(w.map(|w| (x.a, x.b + n, w + tail)));
        }
        // Without a cue 9.30-12.30 may be times or decimals: as written, but for an amount ($1.38-1.42, 1,50-2,20 m).
        let amount = [&self.cues.currency, &self.cues.amount_after].iter().any(|y| letters.starts(after, y).is_some());
        (range.is_some() && !alone && x.lead.is_none() && !x.signed() && !amount).then_some(None)
    }

    /// A time with its seconds (14:45:15).
    fn seconds(&self, x: &Span) -> Rule {
        let nums: Vec<u64> = x.parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
        let fits = matches!(nums[..], [..24, ..60, ..60]) && x.parts[1..].iter().all(|p| p.len() == 2);
        let sign = |c| self.time_signs.contains(&c) && !self.group.contains(&c) && !self.decimal.contains(&c);
        // The word of the whole hour, where the text has it after the number too (14:45:15 Uhr).
        let hour = || x.letters.starts(x.after, &[self.time.get(1)?.get(1)?.0.trim()]);
        // A letter after one more sign makes it an address (12:34:56:ab:cd:ef).
        let longer = x.after.strip_prefix(INNER).is_some_and(|r| r.starts_with(is_letter));
        if !fits || !x.marks.chars().all(sign) || longer {
            return None;
        }
        let long = self.duration.as_ref().and_then(|(t, w)| Some((t, x.letters.starts(x.after, w)?)));
        let (tpl, n) = long.or_else(|| Some((self.seconds.as_ref()?, hour().unwrap_or(0))))?;
        Some(self.fill(tpl, &nums).map(|w| (x.a, x.b + n, w)))
    }

    /// A date of dates. An ordinal day at the start takes the ordinal set before the month (der erste Oktober).
    fn date(&self, x: &Span) -> Rule {
        let (_, _, _, tpl) = x.date?;
        let words = || {
            let nums: Vec<u64> = x.parts.iter().filter_map(|p| p.parse().ok()).collect();
            let w = self.fill(tpl, &nums)?;
            let day = |set: usize| self.rbnf.spell(set, *nums.first()?, None);
            let cued = tpl[0].1.filter(|x| self.ordinals.iter().any(|y| y.1 == *x)).and_then(|set| {
                let rest = w.strip_prefix(&day(set)?[..])?;
                Some(day(self.ordinal_cue(x.before, rest)?)? + rest)
            });
            Some((x.a, x.b, x.once(&tpl[0].0, cued.unwrap_or(w))))
        };
        Some(words())
    }

    /// Digit by digit: a leading zero (007, 02351/9099-0) but not before a counter or an after sign (07月), a digits
    /// cue, or a long plain number with no counter or amount cue.
    fn code(&self, x: &Span) -> Rule {
        let (t, parts) = (x.t, &x.parts);
        let counted = || x.cue(&self.cues.amount_before, &self.cues.amount_after) || x.cue(&[], &self.cues.counters);
        let signs = t.contains(INNER);
        let code = x.plain && zero(t)
            || (signs || t.contains(char::is_whitespace))
                && (zero(parts[0]) || parts[1..].iter().any(|p| p.len() > 3 && zero(p)));
        // A part of three or more digits with a leading zero (04461-92110), or a long part and a shorter one (CEP
        // 78010-500), is a code whatever the cues, but not the groups of an amount (10,000-15,000).
        let amounts = t.split_once('-').is_some_and(|(p, q)| match (self.value(p), self.value(q)) {
            (Some(p), Some(q)) => (p.grouped || q.grouped) && p.plain_or_up(&q),
            _ => false,
        });
        let strong = !amounts && (x.plain || signs) && parts.iter().any(|p| p.len() > 2 && p.starts_with('0'))
            || x.marks == "-" && parts[0].len() > 4 && parts[1].len() < parts[0].len();
        let digits = (code && !counted() || strong) && !x.signed()
            || x.cue(&self.cues.digits_before, &self.cues.digits_after)
            || x.plain && t.len() >= LONG && !counted() && !x.signed();
        digits.then(|| Some((x.a, x.b, self.names(t)?)))
    }

    /// A score: two numbers with a colon that is no time (2:1), or with a hyphen, the first not the smaller one,
    /// without a sign or a cue of an amount or a time (3-2, not 2-3 nor 22-6 Uhr).
    fn score(&self, x: &Span) -> Rule {
        let colon = x.t.split_once(SCORE).filter(|(p, q)| p.len() <= 3 && q.len() <= 3);
        let falling = || {
            let c = &self.cues;
            let counted = x.cue(&c.amount_before, &c.amount_after)
                || x.cue(&c.time_before, &c.counters)
                || x.cue(&[], &c.time_after);
            // Another group of digits before it makes it a phone number (37 48 32-0).
            let group = x.from > 0 && x.before == " ";
            let bare = !counted
                && !group
                && x.lead.is_none()
                && x.unit.is_none()
                && x.parts.iter().all(|p| p.len() < 3 && !zero(p));
            let (p, q) = x.t.split_once('-').filter(|_| bare)?;
            (p.parse::<u64>().ok()? >= q.parse().ok()?).then_some((p, q))
        };
        let (p, q) = colon.or_else(falling)?;
        let (nums, tpl) = ([p.parse().ok()?, q.parse().ok()?], self.score.as_ref()?);
        Some(self.fill(tpl, &nums).map(|w| (x.a, x.b, w)))
    }

    /// Three or more numbers joined by one range word, with the sign after the last (2 x 4 x 6 cm).
    fn chain(&self, x: &Span) -> Rule {
        let (word, (_, _, said)) = (x.word?, x.cut?);
        let nums: Vec<Value> = x.t.split(word).map(|p| self.value(p)).collect::<Option<_>>()?;
        let say = |v: &Value| self.rbnf.spell(self.cardinal, v.int, v.frac.as_deref());
        (nums.len() > 2).then(|| {
            let w = nums.iter().map(say).collect::<Option<Vec<_>>>()?.join(said);
            let lead = x.lead.map(|(n, y, _)| (n, 0, &y[0][..]));
            Some(match lead.or(x.unit.map(|(n, y, _)| (0, n, &y[0][..]))) {
                Some((m, n, [(head, None), (tail, _)])) => (x.a - m, x.b + n, format!("{head}{w}{tail}")),
                _ => (x.a, x.b, w),
            })
        })
    }

    /// A range of two numbers (range_of). A fraction of two single digits (1/2) and other spans with an inner sign,
    /// such as a version number, stay as written.
    fn span_range(&self, x: &Span) -> Rule {
        if x.t.len() == 3 && x.word.is_some_and(|k| k == "/") {
            return Some(None);
        }
        if let Some((p, q, word)) = x.cut
            && let (Some(v), Some(u)) = (self.value(p), self.value(q))
        {
            return Some(self.range_of(x, [(p, &v), (q, &u)], word));
        }
        x.t.contains(INNER).then_some(None)
    }

    /// The words of a range from p to q, with word between them, and its sign before or after. With a dash and no sign
    /// one with group signs or a fraction must go up, else it is a code (809 555-1234) and stays as written.
    fn range_of(&self, x: &Span, [p, q]: [(&str, &Value); 2], word: &str) -> Option<Words> {
        let code = |(t, v): (&str, &Value)| v.frac.is_some() && t.starts_with('0') && t[1..].starts_with(is_digit);
        let up = x.word.is_some() || x.lead.is_some() || p.1.plain_or_up(q.1) || x.signed();
        if code(p) || code(q) || !up {
            return None;
        }
        let say = |set: usize, v: &Value| self.rbnf.spell(set, v.int, v.frac.as_deref());
        // The first number picks the form of both (1972–75 as years), an amount after a sign before ($1990-2000).
        let set = if x.lead.is_some() { self.cardinal } else { self.choose(p.1, x) };
        let w = format!("{}{word}{}", say(set, p.1)?, say(set, q.1)?);
        let w = w.trim();
        // A sign takes in the range. A template without a rule set goes around both numbers (10-12 m, 3-5%, $20-30),
        // one with a rule set of its own gives that set to both (December 10-15, 3～5人 サンニンカラゴニン).
        let around = |tpl: &Template, first: Option<usize>, scale: &str| {
            let [(head, slot), (tail, _)] = &tpl[..] else { return None };
            let w = match slot {
                None => format!("{head}{w}{scale}{tail}"),
                Some(own) => {
                    let (one, two) = (say(first.unwrap_or(*own), p.1)?, say(*own, q.1)?);
                    format!("{head}{one}{word}{two}{scale}{tail}")
                }
            };
            Some(w.trim().to_string())
        };
        // A sign before with a scale word first, as for a number: the scale may be a sign after too ($20-30m).
        if let (Some((n, y, _)), Some((k, scale))) = (x.lead, self.scale_text(x))
            && let Some(w) = around(&y[0], None, &scale)
        {
            return Some((x.a - n, x.b + k, w));
        }
        // A sign after, as for a number. A tight sign is part of the second number only (4x4s four by fours).
        if let Some((n, y, k)) = x.unit.filter(|y| y.1[0].len() == 2) {
            let y = y.get(self.single(x)).unwrap_or(&y[0]);
            return Some(self.kept_sign(
                x,
                n,
                k,
                x.once(&y[0].0, around(y, self.tight.contains(k).then_some(set), "")?),
            ));
        }
        if let Some((n, y, _)) = x.lead
            && let Some(w) = around(&y[0], None, "")
        {
            return Some((x.a - n, x.b, w));
        }
        Some((x.a, x.b, w.to_string()))
    }

    /// The words w of a span with the after sign k of n bytes. Without spaces a sign that the template keeps at its end
    /// stays in the text after the span (3G), so that read gives what ipa gives.
    fn kept_sign(&self, x: &Span, n: usize, k: &str, w: String) -> Words {
        match w.strip_suffix(k) {
            Some(w) if self.space.is_empty() && n == k.len() => (x.a, x.b, w.to_string()),
            _ => (x.a, x.b + n, w),
        }
    }

    /// The bytes of the scale word after the number and its text inside the template of a sign (R$ 40 milhões: quarenta
    /// milhões de reais).
    fn scale_text(&self, x: &Span) -> Option<(usize, String)> {
        let (k, w, j) = x.scale?;
        let said = j.strip_prefix('=').map_or_else(|| format!("{w}{j}"), str::to_string);
        Some((k, format!("{}{said}", if self.space.is_empty() { "" } else { " " })))
    }

    /// The template of a sign to take: 1, that for one, after a word of one_after (a $50 bill), else 0.
    fn single(&self, x: &Span) -> usize {
        let head = x.lead.and_then(|y| x.before.strip_suffix(y.2.as_str())).unwrap_or(x.before);
        usize::from(x.letters.ends(head, &self.one_after).is_some())
    }

    /// One number with the signs around it, else by the rule set of choose.
    fn amount(&self, x: &Span) -> Option<Words> {
        let (a, b, after) = (x.a, x.b, x.after);
        let v = self.value(x.t)?;
        let single = self.single(x);
        let one = single.max(usize::from(v.int == 1 && v.frac.is_none()));
        let form = |x: &[Template]| self.fill_value(x.get(one).unwrap_or(&x[0]), &v, "");
        // Money with two fraction digits: the whole amount, then the cents (R$ 960,71, 10,00 € zehn Euro).
        let money = |x: &[Template], k: &String| {
            let (c, f) = (self.cents.get(k)?, v.frac.as_deref().filter(|f| f.len() == 2)?);
            let whole = |one: usize| self.fill(x.get(one).unwrap_or(&x[0]), &[v.int]);
            let one = usize::from(v.int == 1);
            match f.parse::<u64>().ok()? {
                0 => whole(one.max(single)),
                n => Some(format!("{} {}", whole(one)?, self.fill(c, &[n])?)),
            }
        };
        let scale = self.scale_text(x);
        // Before a sign after, which may be the scale word itself (mil).
        if let (Some((n, y, _)), Some((k, tail))) = (x.lead, &scale) {
            return Some((a - n, b + k, self.fill_value(y.get(single).unwrap_or(&y[0]), &v, tail)?));
        }
        // A scale word and a currency sign after (3 Mrd. €).
        if let Some((k, tail)) = &scale
            && let Some((n, y)) = self.after.iter().find_map(|(c, y)| {
                let money = self.before.iter().any(|y| y.0 == *c);
                Some((self.after_sign(&after[*k..], c, x.letters).filter(|_| money)?, y))
            })
        {
            // One of a scale word has its own template (eine Million Euro).
            let own = x.unit.filter(|y| v.int == 1 && v.frac.is_none() && y.0 == *k).and_then(|y| y.1.get(1));
            let w = match (own, y[0].last()) {
                (Some(t), Some((unit, _))) => self.fill_value(t, &v, "")? + unit,
                _ => self.fill_value(y.get(single).unwrap_or(&y[0]), &v, tail)?,
            };
            return Some((a, b + k + n, w));
        }
        // An after sign that a digit follows (1日3回: per day), where no earlier span stands before it (3月1日10時 is a
        // date).
        let dated = x.from > 0 && x.before.chars().all(space);
        for (k, y) in self.after_digit.iter().filter(|_| !dated) {
            if let Some(n) = self.after_sign(after, k, x.letters)
                && after[n..].starts_with(is_digit)
            {
                // The space at the end of the sign stays in the text (3대 0). One only in the template parts the word
                // from the next number (7월12일).
                let part = !k.ends_with(' ') && y[0].last().is_some_and(|x| x.0.ends_with(' '));
                let gap = if part { " " } else { "" };
                return Some((a, b + n - (k.len() - k.trim_end().len()), form(y)? + gap));
            }
        }
        if let Some((n, y, k)) = x.unit {
            if let Some(w) = money(y, k) {
                return Some((a, b + n, w));
            }
            let w = x.once(&y[0][0].0, form(y)?);
            // A word before stands before both (§ 219a: Paragraf zweihundertneunzehn a).
            if let Some((m, y, _)) = x.lead
                && let [(head, None), (tail, _)] = &y[0][..]
                && tail.is_empty()
            {
                return Some((a - m, b + n, format!("{head}{w}")));
            }
            // The rest of a row that starts with the sign takes its part of the row's reading (3月末).
            if let Some((m, t)) = self.tail(k.len(), &after[n - k.len()..], x.letters) {
                return Some((a, b + n + m, w + t));
            }
            return Some(self.kept_sign(x, n, k, w));
        }
        if let Some((n, y, k)) = x.lead {
            if let Some(w) = money(y, k) {
                return Some((a - n, b + x.currency.unwrap_or(0), w));
            }
            return Some((a - n, b, form(y)?));
        }
        Some((a, b, self.rbnf.spell(self.choose(&v, x), v.int, v.frac.as_deref())?))
    }

    /// The words of the digits t by rule set set.
    fn int(&self, set: usize, t: &str) -> Option<String> {
        self.rbnf.spell(set, t.parse().ok()?, None)
    }

    /// The digits of t one by one, by their names.
    fn names(&self, t: &str) -> Option<String> {
        let names = t.bytes().filter(u8::is_ascii_digit).map(|d| match self.digits.get(usize::from(d - b'0')) {
            Some(x) => Some(x.clone()),
            None => self.rbnf.spell(self.cardinal, u64::from(d - b'0'), None),
        });
        Some(names.collect::<Option<Vec<String>>>()?.join(&self.space))
    }

    /// The rule set of a plain number v: cardinal with a fraction, else year (in the year range, with a cue where the
    /// section needs one, no amount cue), else counted before a counter, else cardinal.
    fn choose(&self, v: &Value, x: &Span) -> usize {
        if v.frac.is_some() {
            return self.cardinal;
        }
        // A word right before the number that gives its rule set (아이오닉 5: 파이브), not before a scale word.
        if let Some((_, set)) = self.set_before.iter().find(|(w, _)| x.letters.ends(x.before, &[w]).is_some())
            && x.scale.is_none()
        {
            return *set;
        }
        let amount = x.cue(&self.cues.amount_before, &self.cues.amount_after);
        // A year of bare_years needs no year cue where no counter follows (as in Chang 2002, but 1025米).
        let bare =
            || self.bare_years.is_some_and(|[lo, hi]| (lo..=hi).contains(&v.int)) && !x.cue(&[], &self.cues.counters);
        if let (Some(y), Some([lo, hi])) = (self.year, self.years)
            && (lo..=hi).contains(&v.int)
            && !v.grouped
            && !amount
            && (!self.year_needs_cue || bare() || x.cue(&[], &self.cues.year_after))
        {
            return y;
        }
        if let Some(c) = self.counted
            && x.cue(&[], &self.cues.counters)
        {
            return c;
        }
        // Agreement with the word after (doscientas personas): the set of the word, else of its longest ending "-x",
        // else of "*". A word with no set passes on to the next one (setecientas mil personas). If the words after it
        // decide nothing, the set of "+" applies.
        let (mut rest, mut passed) = (x.after, false);
        while !self.agree.is_empty() {
            let r = rest.strip_prefix(space).unwrap_or(rest);
            let w = first_word(r);
            if !w.starts_with(char::is_lowercase) {
                break;
            }
            let ending = w.char_indices().find_map(|(k, _)| self.agree.get(&format!("-{}", &w[k..])));
            match self.agree.get(w).or(ending).or_else(|| self.agree.get("*")) {
                Some(Some(set)) => return *set,
                Some(None) => (rest, passed) = (&r[w.len()..], true),
                None => break,
            }
        }
        match self.agree.get("+") {
            Some(Some(set)) if passed => *set,
            _ => self.cardinal,
        }
    }

    /// The bytes of the after sign k at the start of after. A tight one must touch the number (1960s, not 46 s). One
    /// that may stand before a number too belongs to the next number where only that one touches it ($20 $15).
    fn after_sign(&self, after: &str, k: &String, letters: &Letters) -> Option<usize> {
        let n = letters.starts(after, &[k])?;
        let space = after.starts_with(char::is_whitespace);
        let next = space && after[n..].starts_with(is_digit);
        // A sign that ends in a digit (the 1/2 of 2 1/2) is no part of a longer number (24 1/2/2020).
        let sign = after[n..].strip_prefix(|c: char| !c.is_whitespace() && !is_letter(c) && !is_digit(c));
        if k.ends_with(is_digit) && sign.unwrap_or(&after[n..]).starts_with(is_digit) {
            return None;
        }
        (!(space && self.tight.contains(k)) && (!next || !self.before.iter().any(|x| x.0 == *k))).then_some(n)
    }

    /// The ordinal rule set by the word before the number and the one after it (der Oktober), else by the one before.
    fn ordinal_cue(&self, before: &str, after: &str) -> Option<usize> {
        let (head, next) = (before.trim_end(), first_word(after.trim_start()));
        let word = &head[head.trim_end_matches(is_letter).len()..];
        self.ordinal_before.get(&format!("{word} {next}")).or_else(|| self.ordinal_before.get(word)).copied()
    }

    /// The number t of digits, group signs and a decimal sign, None if the groups after the first are not of 3 digits.
    fn value(&self, t: &str) -> Option<Value> {
        // A decimal sign used twice, or LOOSE_GROUP once before 000 (loose_three: any three digits), groups digits
        // where no group sign does (1,300,000, 10,000 personas), but not in a number under one (0,125).
        let loose = t.chars().find(|c| self.decimal.contains(c)).filter(|&c| {
            let three = |(p, q): (&str, &str)| q == "000" || self.loose_three && q.len() == 3 && p != "0";
            !t.contains(|x| self.group.contains(&x))
                && (t.matches(c).count() > 1 || c == LOOSE_GROUP && t.split_once(c).is_some_and(three))
        });
        let (int, frac) = match t.find(|c| self.decimal.contains(&c)).filter(|_| loose.is_none()) {
            Some(k) => (&t[..k], Some(&t[k + t[k..].chars().next()?.len_utf8()..])),
            None => t
                .split_once(LOOSE_DECIMAL)
                .filter(|(_, f)| self.group.contains(&LOOSE_DECIMAL) && !f.contains(LOOSE_DECIMAL) && f.len() != 3)
                .map_or((t, None), |(i, f)| (i, Some(f))),
        };
        let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
        if !frac.is_none_or(digits) {
            return None;
        }
        let groups: Vec<&str> = int.split(|c| loose == Some(c) || self.group.contains(&c)).collect();
        let ok = groups.iter().all(|g| digits(g))
            && (groups.len() == 1 || groups[0].len() <= 3 && groups[1..].iter().all(|g| g.len() == 3));
        let int = ok.then(|| groups.concat())?.parse().ok()?;
        Some(Value { int, frac: frac.map(String::from), grouped: groups.len() > 1 })
    }

    /// Template tpl with its slots filled by nums in order, each by its rule set or the cardinal, the text trimmed.
    fn fill(&self, tpl: &Template, nums: &[u64]) -> Option<String> {
        let mut out = String::new();
        for (k, (text, slot)) in tpl.iter().enumerate() {
            out.push_str(text);
            if k + 1 < tpl.len() {
                out.push_str(&self.rbnf.spell(slot.unwrap_or(self.cardinal), *nums.get(k)?, None)?);
            }
        }
        Some(out.trim().to_string())
    }

    /// Template tpl with its one slot filled by v and then scale (a sign template: 5 %, 3,5 €, $5 million).
    fn fill_value(&self, tpl: &Template, v: &Value, scale: &str) -> Option<String> {
        // A form without a slot (un euro, eine Million).
        if let [(text, None)] = &tpl[..] {
            return Some(text.trim().to_string());
        }
        let [(head, slot), (tail, _)] = &tpl[..] else { return None };
        let n = self.rbnf.spell(slot.unwrap_or(self.cardinal), v.int, v.frac.as_deref())?;
        Some(format!("{head}{n}{scale}{tail}").trim().to_string())
    }
}
