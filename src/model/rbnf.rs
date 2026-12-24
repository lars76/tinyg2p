//! Rule-based number formats (RBNF): the spellout rules of CLDR (`common/rbnf/<lang>.xml`) in the numbers section of a
//! model. A rule set "%name:" is a list of rules "key: text;". A key is a base value with an optional radix (100,
//! 1100/100), or x.x for a number with a fraction. Other keys (-x, Inf, NaN, 0.x) are skipped. In a text:
//! - << writes the quotient by the divisor, >> the remainder, == the number, by the rule's own set or a named one
//!   (<%name<). >>> writes the remainder by the rule before this one.
//! - In an x.x rule << writes the integer part, >> the fraction digits one by one (see Rbnf::spell), >>> without
//!   spaces.
//! - [text|other] writes other where the remainder (in an x.x rule the part it holds) is 0, [text] nothing.
//! - $(cardinal,one{a}other{b})$ writes a where the quotient is 1, else b.
//! - A text that starts with ' keeps the spaces after it. The divisor is the highest power of the radix (10 by
//!   default) at or below the base value. If a number is a multiple of the divisor and the base value is not, the rule
//!   before is taken (the rollback of ICU). A decimal format (=0=) has no spelling.

use rustc_hash::FxHashMap;
use serde::Deserialize;

/// The part of the number a substitution writes.
#[derive(Clone, Copy, PartialEq)]
enum Take {
    Quotient,
    Remainder,
    /// >>>: the remainder by the rule before, or the fraction digits without spaces.
    Previous,
    Whole,
}

/// The rule set of a substitution: the rule's own, a named one, or a decimal format (no spelling).
#[derive(Clone, Copy)]
enum Target {
    Own,
    Set(usize),
    Digits,
}

enum Part {
    Text(String),
    Sub(Take, Target),
    Opt(Vec<Part>, Vec<Part>),
    Plural(String, String),
}

struct Rule {
    base: u64,
    divisor: u64,
    parts: Vec<Part>,
}

#[derive(Default)]
struct Set {
    rules: Vec<Rule>,
    fraction: Option<Rule>,
}

/// The rule sets of a rule text, by name (with its % or %%).
#[derive(Deserialize, Default)]
#[serde(try_from = "String")]
pub struct Rbnf {
    sets: Vec<Set>,
    pub names: FxHashMap<String, usize>,
}

/// The deepest nesting of rule sets: a deeper spelling (a loop of == rules) has none.
const DEPTH: usize = 48;

fn takes(parts: &[Part], t: Take) -> bool {
    parts.iter().any(|p| match p {
        Part::Sub(x, _) => *x == t || t == Take::Remainder && *x == Take::Previous,
        Part::Opt(a, b) => takes(a, t) || takes(b, t),
        _ => false,
    })
}

impl TryFrom<String> for Rbnf {
    type Error = String;
    /// The error names what is malformed: an unknown rule set, a key or a bracket.
    fn try_from(text: String) -> Result<Rbnf, String> {
        let bad = |what: &str, x: &str| format!("model numbers rules: {what} {x:?}");
        let mut raw: Vec<(String, Vec<(&str, &str)>)> = vec![];
        for chunk in text.split(';') {
            let mut c = chunk.trim_start();
            if c.starts_with('%') {
                let (name, rest) = c.split_once(':').ok_or_else(|| bad("a rule set without a colon", c))?;
                raw.push((name.trim().to_string(), vec![]));
                c = rest.trim_start();
            }
            if c.is_empty() {
                continue;
            }
            let (key, t) = c.split_once(':').ok_or_else(|| bad("a rule without a colon", c))?;
            let t = t.trim_start();
            let t = t.strip_prefix('\'').unwrap_or_else(|| t.trim_end());
            raw.last_mut().ok_or_else(|| bad("a rule before the first rule set", c))?.1.push((key.trim(), t));
        }
        let names: FxHashMap<String, usize> = raw.iter().enumerate().map(|(i, x)| (x.0.clone(), i)).collect();
        let mut sets = vec![];
        for (_, rules) in &raw {
            let mut set = Set::default();
            for &(key, t) in rules {
                let parts = parse(t, &names)?;
                if key == "x.x" {
                    set.fraction = Some(Rule { base: 0, divisor: 1, parts });
                    continue;
                }
                let (b, r) = key.split_once('/').unwrap_or((key, "10"));
                let (Ok(base), Ok(radix)) = (b.parse::<u64>(), r.parse::<u64>()) else {
                    // -x, Inf, NaN and the like: no number the pass writes takes them.
                    continue;
                };
                if radix < 2 || set.rules.last().is_some_and(|x: &Rule| x.base >= base) {
                    return Err(bad("a radix below 2 or a base value not above the one before", key));
                }
                let mut divisor = 1u64;
                while let Some(d) = divisor.checked_mul(radix).filter(|&d| d <= base) {
                    divisor = d;
                }
                set.rules.push(Rule { base, divisor, parts });
            }
            sets.push(set);
        }
        Ok(Rbnf { sets, names })
    }
}

impl Rbnf {
    /// The words of n by rule set set, None where the rules give none (a decimal format, no rule, a loop). frac: the
    /// fraction digits (None for an integer), and the most of them that >> of an x.x rule writes as one number after
    /// their leading zeros (3,14 trois virgule quatorze, 0,05 zéro virgule zéro cinq). 0: every digit by itself.
    pub fn spell(&self, set: usize, n: u64, frac: Option<(&str, usize)>) -> Option<String> {
        let mut out = String::new();
        self.write(set, n, frac, 0, &mut out)?;
        Some(out)
    }

    fn write(&self, set: usize, n: u64, frac: Option<(&str, usize)>, depth: usize, out: &mut String) -> Option<()> {
        if depth > DEPTH {
            return None;
        }
        let s = &self.sets[set];
        if frac.is_some() {
            let r = s.fraction.as_ref()?;
            return self.parts(&At { set, i: None, r, n, frac, depth }, &r.parts, out);
        }
        let mut i = s.rules.iter().rposition(|r| r.base <= n)?;
        let r = &s.rules[i];
        if i > 0 && takes(&r.parts, Take::Remainder) && n.is_multiple_of(r.divisor) && !r.base.is_multiple_of(r.divisor)
        {
            i -= 1;
        }
        let r = &s.rules[i];
        self.parts(&At { set, i: Some(i), r, n, frac: None, depth }, &r.parts, out)
    }

    /// Write parts of the rule at.r for at.n.
    fn parts(&self, at: &At, parts: &[Part], out: &mut String) -> Option<()> {
        let (n, frac, depth) = (at.n, at.frac, at.depth + 1);
        let (hi, lo) = (n / at.r.divisor, n % at.r.divisor);
        for p in parts {
            match p {
                Part::Text(t) => out.push_str(t),
                Part::Plural(one, other) => out.push_str(if hi == 1 { one } else { other }),
                Part::Opt(a, b) => {
                    let drop = match frac {
                        Some((f, _)) => takes(a, Take::Quotient) && n == 0 || takes(a, Take::Remainder) && f.is_empty(),
                        None => lo == 0,
                    };
                    self.parts(at, if drop { b } else { a }, out)?;
                }
                &Part::Sub(take, target) => {
                    let own = match target {
                        Target::Own => at.set,
                        Target::Set(k) => k,
                        Target::Digits => return None,
                    };
                    match (take, frac) {
                        (Take::Whole, _) => self.write(own, n, frac, depth, out)?,
                        (Take::Quotient, Some(_)) => self.write(own, n, None, depth, out)?,
                        (_, Some((f, whole))) => {
                            // Up to whole digits: the leading zeros one by one, then the rest as one number.
                            let rest = f.trim_start_matches('0');
                            let one = take == Take::Remainder && (1..=whole).contains(&f.len());
                            let (zeros, last) = if one { (&f[..f.len() - rest.len()], rest) } else { (f, "") };
                            let numbers = zeros.bytes().map(|d| u64::from(d - b'0')).chain(last.parse().ok());
                            for (k, d) in numbers.enumerate() {
                                if k > 0 && take == Take::Remainder {
                                    out.push(' ');
                                }
                                self.write(own, d, None, depth, out)?;
                            }
                        }
                        (Take::Quotient, None) => self.write(own, hi, None, depth, out)?,
                        (Take::Remainder, None) => self.write(own, lo, None, depth, out)?,
                        (Take::Previous, None) => {
                            let i = at.i?.checked_sub(1)?;
                            let r = &self.sets[at.set].rules[i];
                            self.parts(&At { set: at.set, i: Some(i), r, n: lo, frac: None, depth }, &r.parts, out)?;
                        }
                    }
                }
            }
        }
        Some(())
    }
}

/// A rule being written: rule i of set (None for x.x), the number n with fraction digits frac, the depth of rule sets.
struct At<'a> {
    set: usize,
    i: Option<usize>,
    r: &'a Rule,
    n: u64,
    frac: Option<(&'a str, usize)>,
    depth: usize,
}

/// The parts of the rule text t.
fn parse(t: &str, names: &FxHashMap<String, usize>) -> Result<Vec<Part>, String> {
    let bad = |what: &str| format!("model numbers rules: {what} in {t:?}");
    let mut out = vec![];
    let mut text = String::new();
    let mut rest = t;
    while let Some(c) = rest.chars().next() {
        let part = match c {
            '[' => {
                let end = rest.find(']').ok_or_else(|| bad("an open bracket"))?;
                let (a, b) = rest[1..end].split_once('|').unwrap_or((&rest[1..end], ""));
                rest = &rest[end + 1..];
                Part::Opt(parse(a, names)?, parse(b, names)?)
            }
            '$' if rest.starts_with("$(") => {
                let end = rest.find(")$").ok_or_else(|| bad("an open plural"))?;
                let (kind, forms) = rest[2..end].split_once(',').ok_or_else(|| bad("a plural without forms"))?;
                let form = |k: &str| {
                    let at = forms.find(&format!("{k}{{"))? + k.len() + 1;
                    Some(forms[at..at + forms[at..].find('}')?].to_string())
                };
                let other = form("other").ok_or_else(|| bad("a plural without other"))?;
                let one = form("one").filter(|_| kind == "cardinal").unwrap_or_else(|| other.clone());
                rest = &rest[end + 2..];
                Part::Plural(one, other)
            }
            '<' | '>' | '=' => {
                let take = match c {
                    '<' => Take::Quotient,
                    '>' => Take::Remainder,
                    _ => Take::Whole,
                };
                if rest.starts_with(">>>") {
                    rest = &rest[3..];
                    Part::Sub(Take::Previous, Target::Own)
                } else {
                    let end = 1 + rest[1..].find(c).ok_or_else(|| bad("an open substitution"))?;
                    let inner = &rest[1..end];
                    rest = &rest[end + 1..];
                    let target = match inner {
                        "" => Target::Own,
                        _ if inner.starts_with('%') => {
                            Target::Set(*names.get(inner).ok_or_else(|| bad(&format!("unknown rule set {inner}")))?)
                        }
                        _ => Target::Digits,
                    };
                    Part::Sub(take, target)
                }
            }
            _ => {
                text.push(c);
                rest = &rest[c.len_utf8()..];
                continue;
            }
        };
        if !text.is_empty() {
            out.push(Part::Text(std::mem::take(&mut text)));
        }
        out.push(part);
    }
    if !text.is_empty() {
        out.push(Part::Text(text));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::Rbnf;

    /// One rule set for each part of the notation, in the form CLDR uses it.
    const RULES: &str = "%n:
        -x: minus >>; x.x: << point >>; 0: zero; 1: one; 2: two; 3: three; 4: four; 5: five; 6: six; 7: seven;
        8: eight; 9: nine; 10: ten; 11: eleven; 12: twelve; 19: nineteen; 20: twenty[->>]; 90: ninety[->>]; 100: << hundred[ >>];
        1000: << thousand[ >>]; 1000000: << $(cardinal,one{million}other{millions})$[ >>]; 1000000000: =#,##0=;
        %year: 0: =%n=; 1100/100: << >%%two>; 2000: =%n=;
        %%two: 0: hundred; 1: oh-=%n=; 10: =%n=;
        %fr: 0: =%n=; 60/20: soixante[->%%et>]; 80/20: quatre-vingt[->>|s];
        %%et: 1: ' et un; 2: =%n=;
        %and: 0: =%n=; 100: << hundred; 101: << hundred and >%n>;
        %digits: x.x: <<.>>>; 0: =%n=; 10: <<>>>;";

    #[test]
    fn each_part_of_the_notation() {
        let r = Rbnf::try_from(RULES.to_string()).unwrap();
        let spell = |r: &Rbnf, set: &str, n: u64, frac: Option<(&str, usize)>| r.spell(r.names[set], n, frac);
        for (set, n, want) in [
            ("%n", 0, "zero"),
            ("%n", 21, "twenty-one"),
            ("%n", 90, "ninety"),
            ("%n", 100, "one hundred"),
            ("%n", 1205, "one thousand two hundred five"),
            ("%n", 1_000_000, "one million"),
            ("%n", 2_000_011, "two millions eleven"),
            // A radix of 100.
            ("%year", 1990, "nineteen ninety"),
            ("%year", 1905, "nineteen oh-five"),
            ("%year", 1900, "nineteen hundred"),
            ("%year", 2000, "two thousand"),
            // The rollback: a multiple of the divisor takes the rule before a base value that is none.
            ("%and", 200, "two hundred"),
            ("%and", 205, "two hundred and five"),
            // A radix of 20, a text for no remainder, a leading space kept by its apostrophe.
            ("%fr", 72, "soixante-twelve"),
            ("%fr", 61, "soixante- et un"),
            ("%fr", 80, "quatre-vingts"),
            ("%fr", 91, "quatre-vingt-eleven"),
            // The remainder by the rule before.
            ("%digits", 25, "twofive"),
        ] {
            assert_eq!(spell(&r, set, n, None).as_deref(), Some(want), "{set} {n}");
        }
        // The digits of a fraction one by one, with and without spaces, or as one number up to whole digits.
        assert_eq!(spell(&r, "%n", 3, Some(("14", 0))).as_deref(), Some("three point one four"));
        assert_eq!(spell(&r, "%digits", 3, Some(("14", 0))).as_deref(), Some("three.onefour"));
        assert_eq!(spell(&r, "%n", 3, Some(("012", 2))).as_deref(), Some("three point zero one two"));
        assert_eq!(spell(&r, "%n", 3, Some(("05", 2))).as_deref(), Some("three point zero five"));
        assert_eq!(spell(&r, "%n", 3, Some(("12", 2))).as_deref(), Some("three point twelve"));
    }

    /// A decimal format (=#,##0=) gives no words, nor does a loop. A malformed text does not load.
    #[test]
    fn no_words() {
        let r = Rbnf::try_from("%a:\n0: =#,##0=;\n10: x=%a=;\n".to_string()).unwrap();
        assert_eq!(r.spell(0, 5, None), None);
        assert_eq!(r.spell(0, 12, None), None);
        for bad in ["%a:\n0: <%b<;", "%a:\n0: [x;", "%a:\n10: x;\n5: y;"] {
            assert!(Rbnf::try_from(bad.to_string()).is_err(), "{bad}");
        }
    }
}
