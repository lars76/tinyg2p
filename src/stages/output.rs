//! Stage 8, output: the IPA table of a run model turns symbols into phones. It has rows "key TAB context TAB items".
//! The context is empty, a character that must come next, or "<" and a character that must come before. Items are
//! phones joined by spaces, and "+x" is a suffix. With the symbol codec every context is empty (runs.rs Symbols::new).
//! The text codec matches the table over the text of the run (Table::apply).

use crate::model::load::{bounded, refuse};
use crate::model::runs::Items;
use rustc_hash::FxHashMap;
use std::borrow::Cow;

/// The context of a row of the IPA table: none, the next character, or the character before.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Ctx {
    Any,
    Next(char),
    Prev(char),
}

/// The rows of an IPA table text (module docs) as key, context and items.
pub(crate) fn table_rows(text: &str) -> Result<Vec<(&str, Ctx, Items)>, String> {
    let mut out = vec![];
    for line in text.lines() {
        let bad = || format!("model ipa line {line:?}");
        let mut it = line.split('\t');
        let (Some(k), Some(ctx), Some(p), None) = (it.next(), it.next(), it.next(), it.next()) else {
            return Err(bad());
        };
        let mut cs = ctx.chars();
        let ctx = match (cs.next(), cs.next(), cs.next()) {
            (None, _, _) => Ctx::Any,
            (Some('<'), Some(c), None) => Ctx::Prev(c),
            (Some(c), None, _) => Ctx::Next(c),
            _ => return Err(format!("model ipa line {line:?}: a context of more than one character")),
        };
        refuse(k.is_empty() || p.split(' ').any(|x| x == "+"), bad)?;
        bounded(p, &format!("ipa key {k}"))?;
        out.push((k, ctx, p.split(' ').filter(|x| !x.is_empty()).map(Box::from).collect()));
    }
    Ok(out)
}

/// The IPA table of the text codec, matched longest key first (apply).
#[derive(Default)]
pub struct Table {
    /// Keyed by the key, or by the key, a tab and the context character (next, prev).
    plain: FxHashMap<Box<str>, Items>,
    next: FxHashMap<Box<str>, Items>,
    prev: FxHashMap<Box<str>, Items>,
    longest: usize,
    /// The characters a key may take from the next unit.
    cross: Vec<char>,
}

/// The items of a key with the context character c in map, keyed by the key, a tab and c. key is left as it was.
fn with_context<'m>(map: &'m FxHashMap<Box<str>, Items>, key: &mut String, c: Option<&char>) -> Option<&'m Items> {
    let c = c.filter(|_| !map.is_empty())?;
    let len = key.len();
    key.push('\t');
    key.push(*c);
    let x = map.get(key.as_str());
    key.truncate(len);
    x
}

impl Table {
    /// The one item of the key c without a context, if it has exactly one.
    pub(crate) fn item(&self, c: char) -> Option<&str> {
        match &**self.plain.get(c.encode_utf8(&mut [0; 4]) as &str)? {
            [x] => Some(x),
            _ => None,
        }
    }

    /// The table of the IPA table text (module docs) and the characters a key may take from the next unit.
    pub(crate) fn new(text: &str, cross: &str) -> Result<Table, String> {
        let mut table = Table::default();
        for (k, ctx, items) in table_rows(text)? {
            let map = match ctx {
                Ctx::Any => &mut table.plain,
                Ctx::Next(_) => &mut table.next,
                Ctx::Prev(_) => &mut table.prev,
            };
            let key = match ctx {
                Ctx::Any => k.to_string(),
                Ctx::Next(x) | Ctx::Prev(x) => format!("{k}\t{x}"),
            };
            if map.insert(key.into(), items).is_some() {
                return Err(format!("model ipa: the key {k} twice with one context"));
            }
            table.longest = table.longest.max(k.chars().count());
        }
        table.cross = cross.chars().collect();
        Ok(table)
    }

    /// The phone items of the string s, owner[i] the unit of character i, into per: longest key first. A context is
    /// seen across units, not beyond s, and not taken. A key reaches into the next unit only with the characters of
    /// cross, and its items go to the unit where it starts. +x joins x to the item before it, unless that ends in x.
    /// Without such an item its key stays as written, as does a character that no key matches.
    pub fn apply<'a>(&'a self, s: &[char], owner: &[usize], per: &mut [Vec<Cow<'a, str>>]) {
        let mut key = String::new();
        let mut last: Option<usize> = None;
        let mut i = 0;
        while i < s.len() {
            let mut hit: Option<(usize, &[Box<str>])> = None;
            for n in (1..=self.longest.min(s.len() - i)).rev() {
                if (i + 1..i + n).any(|q| owner[q] != owner[i] && !self.cross.contains(&s[q])) {
                    continue;
                }
                key.clear();
                key.extend(&s[i..i + n]);
                let found = with_context(&self.next, &mut key, s.get(i + n))
                    .or_else(|| with_context(&self.prev, &mut key, i.checked_sub(1).map(|j| &s[j])))
                    .or_else(|| self.plain.get(key.as_str()));
                if let Some(items) = found {
                    hit = Some((n, items));
                    break;
                }
            }
            let Some((n, items)) = hit else {
                per[owner[i]].push(Cow::Owned(s[i].to_string()));
                last = None;
                i += 1;
                continue;
            };
            if items.is_empty() && last.is_none() {
                per[owner[i]].push(Cow::Owned(s[i..i + n].iter().collect()));
            }
            for x in items {
                match (x.strip_prefix('+'), last) {
                    (Some(sfx), Some(u)) => {
                        if let Some(it) = per[u].last_mut().filter(|it| !it.ends_with(sfx)) {
                            it.to_mut().push_str(sfx);
                        }
                    }
                    (Some(_), None) => per[owner[i]].push(Cow::Owned(s[i..i + n].iter().collect())),
                    (None, _) => {
                        per[owner[i]].push(Cow::Borrowed(&**x));
                        last = Some(owner[i]);
                    }
                }
            }
            i += n;
        }
    }
}
