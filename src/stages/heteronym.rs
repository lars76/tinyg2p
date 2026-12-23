//! Heteronyms: words with one spelling and several readings that depend on the sentence (a record, to record). A small
//! recurrent network reads the words around such a word and scores its readings (Heteronyms::choose).

use crate::model::classes::{APOSTROPHE, Classes};
use crate::model::load::{packed, refuse, section};
use crate::packed::Packed;
use crate::stages::scan::{Key, cut_at, is_letter, tag_end, tag_start};
use rustc_hash::FxHashMap;
use serde::Deserialize;

/// The outputs of the network that stand for a reading, and its phones joined by spaces.
type Choice = (Vec<usize>, String);

/// The heteronyms section of the model file. A word near the heteronym is lower case, NUMBER, or one other character.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HeteronymsFile {
    /// Each word with its readings. The order of the words is the one of their rows in the weights.
    words: Vec<(String, Vec<Choice>)>,
    /// The words with a vector of their own, joined by spaces, from row 1. Row 0 is for any other word.
    near: String,
    /// The last three letters with a vector, the same way. Row 0 is for any other ending, 1 for a name (a capital
    /// inside a sentence, for a word not in near), 2 for the edge of the text.
    endings: String,
    /// The number of words read on each side.
    side: usize,
    /// The numbers of a word vector, of the state, of a heteronym vector, and of outputs.
    sizes: [usize; 4],
    /// The binary section of the weights: per matrix its scale as a little-endian f32, then its rows as signed bytes.
    /// In order: near, endings, the vectors of the words and their biases, the two layers (left, right) as input and
    /// state matrix, the hidden and the output layer. A row per number that comes in, and in all but the state matrices
    /// a last row for the bias.
    weights: String,
}

/// A written number as a neighbour (HeteronymsFile).
const NUMBER: &str = "#";
/// The rows of the endings for a name and for the edge of the text (HeteronymsFile).
const NAME: usize = 1;
const EDGE: usize = 2;
/// The characters after which a capital starts a sentence, a quote or a title, so it marks no name.
const OPENS: &str = ".!?:\"“”‘()[]*•-–—";

/// The marks that can enclose a word: quotes, brackets and markdown stars.
const WRAPS: &str = "\"“”„«»‘’()[]*_";
const BRACKETS: &str = "()[]";

/// The most words read on each side, and the largest size (HeteronymsFile).
const MOST: (usize, usize) = (64, 4096);

/// Rows of numbers of one width.
struct Matrix {
    width: usize,
    rows: Vec<f32>,
}

impl Matrix {
    /// The next matrix of the weights b, which move past it. None if b is too short or the scale is no number.
    fn new(b: &mut &[u8], rows: usize, width: usize) -> Option<Matrix> {
        let (scale, rest) = b.split_first_chunk::<4>()?;
        let (body, rest) = rest.split_at_checked(rows.checked_mul(width)?)?;
        let scale = Some(f32::from_le_bytes(*scale)).filter(|x| x.is_finite())?;
        *b = rest;
        Some(Matrix { width, rows: body.iter().map(|&x| scale * f32::from(x as i8)).collect() })
    }

    fn row(&self, i: usize) -> &[f32] {
        &self.rows[i * self.width..][..self.width]
    }

    /// Adds to sum the rows, each times its number in x.
    fn add(&self, x: &[f32], sum: &mut [f32]) {
        for (i, a) in x.iter().enumerate() {
            sum.iter_mut().zip(self.row(i)).for_each(|(s, w)| *s += a * w);
        }
    }

    /// The bias, the row after those of x, plus the rows, each times its number in x.
    fn times(&self, x: &[f32]) -> Vec<f32> {
        let mut sum = self.row(x.len()).to_vec();
        self.add(x, &mut sum);
        sum
    }
}

/// A curve from -1 to 1 near tanh, without its cost.
fn squash(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

/// A gated recurrent layer (GRU). A row of its matrices holds the weights for the reset gate, the update gate, the
/// state.
struct Layer {
    /// The input matrix times each row of the near words and of the endings, so that a step only adds two rows.
    near: Matrix,
    endings: Matrix,
    state: Matrix,
    /// The state after 0, 1, ... edges, which most sentences start with on one side.
    edges: Vec<Vec<f32>>,
}

impl Layer {
    /// The layer from its input matrix, whose last row is the bias, and its state matrix, for side words.
    fn new(input: &Matrix, state: Matrix, near: &Matrix, endings: &Matrix, side: usize) -> Layer {
        let through = |m: &Matrix, bias: bool| {
            let rows = m.rows.chunks(m.width).flat_map(|x| {
                let mut sum = if bias { input.row(m.width).to_vec() } else { vec![0.0; input.width] };
                input.add(x, &mut sum);
                sum
            });
            Matrix { width: input.width, rows: rows.collect() }
        };
        let edges = vec![vec![0.0; state.width / 3]];
        let mut layer = Layer { near: through(near, true), endings: through(endings, false), state, edges };
        for k in 1..=side {
            layer.edges.push(layer.run(&vec![(0, EDGE); k]));
        }
        layer
    }

    /// The state after the words xs, each the row of its word and of its ending, from a state of zeros.
    fn run(&self, xs: &[(usize, usize)]) -> Vec<f32> {
        let gate = |x: f32| 0.5 + 0.5 * squash(x);
        let n = self.state.width / 3;
        let known = xs.iter().take_while(|&&x| x == (0, EDGE)).count().min(self.edges.len() - 1);
        let (mut h, mut b) = (self.edges[known].clone(), vec![0.0; 3 * n]);
        for &(near, ending) in &xs[known..] {
            b.fill(0.0);
            self.state.add(&h, &mut b);
            let a = self.near.row(near).iter().zip(self.endings.row(ending));
            let a: Vec<f32> = a.map(|(x, y)| x + y).collect();
            for (i, h) in h.iter_mut().enumerate() {
                let (reset, keep) = (gate(a[i] + b[i]), gate(a[n + i] + b[n + i]));
                *h = (1.0 - keep) * squash(a[2 * n + i] + reset * b[2 * n + i]) + keep * *h;
            }
        }
        h
    }
}

/// The heteronyms of a language with the network that picks their readings (HeteronymsFile).
pub struct Heteronyms {
    /// The row of each word.
    index: FxHashMap<String, u32>,
    /// Per row its readings with their outputs.
    readings: Vec<Vec<(Vec<usize>, Packed)>>,
    near: FxHashMap<String, usize>,
    endings: FxHashMap<String, usize>,
    side: usize,
    own: Matrix,
    bias: Matrix,
    left: Layer,
    right: Layer,
    hidden: Matrix,
    output: Matrix,
}

impl Heteronyms {
    pub(crate) fn new(f: HeteronymsFile, binary: &FxHashMap<String, &[u8]>) -> Result<Heteronyms, String> {
        let bad = |why: &str| format!("model heteronyms: {why}");
        let rows = |text: &str, from: usize| -> FxHashMap<String, usize> {
            text.split(' ').enumerate().map(|(i, w)| (w.to_string(), i + from)).collect()
        };
        let (near, endings) = (rows(&f.near, 1), rows(&f.endings, 3));
        let twice = |text: &str, map: &FxHashMap<String, usize>| map.len() < text.split(' ').count();
        refuse(twice(&f.near, &near) || twice(&f.endings, &endings), || bad("a near word or an ending twice"))?;
        let [dim, state, own, outputs] = f.sizes;
        let odd = f.side > MOST.0 || f.sizes.iter().any(|&x| x == 0 || x > MOST.1);
        refuse(odd, || bad("side or a size out of range"))?;
        let n = f.words.len();
        let mut b = section(&f.weights, "heteronyms weights", binary)?;
        let mut next = |rows: usize, width: usize| {
            Matrix::new(&mut b, rows, width).ok_or_else(|| bad("weights cut off or a scale that is no number"))
        };
        let (near_rows, ending_rows) = (next(near.len() + 1, dim)?, next(endings.len() + 3, dim)?);
        let (own_rows, bias) = (next(n, own)?, next(n, outputs)?);
        let mut layer = || {
            Ok::<_, String>(Layer::new(
                &next(dim + 1, 3 * state)?,
                next(state, 3 * state)?,
                &near_rows,
                &ending_rows,
                f.side,
            ))
        };
        let (left, right) = (layer()?, layer()?);
        let (hidden, output) = (next(2 * state + own + 1, state)?, next(state + 1, outputs)?);
        refuse(!b.is_empty(), || bad("weights left over"))?;
        let (mut index, mut readings) = (FxHashMap::default(), vec![]);
        for (w, list) in f.words {
            let wrong = list.is_empty() || list.iter().any(|x| x.0.is_empty() || x.0.iter().any(|&o| o >= outputs));
            refuse(wrong || w != w.to_lowercase(), || bad(&format!("the word {w}")))?;
            let list = list.into_iter().map(|(o, r)| Ok((o, packed(&r)?))).collect::<Result<_, String>>()?;
            refuse(index.insert(w, readings.len() as u32).is_some(), || bad("a word twice"))?;
            readings.push(list);
        }
        Ok(Heteronyms {
            index,
            readings,
            near,
            endings,
            side: f.side,
            own: own_rows,
            bias,
            left,
            right,
            hidden,
            output,
        })
    }

    /// The row of the word with cache key key, None if it is no heteronym. Quotes and hyphens at its ends do not count.
    pub(crate) fn find(&self, key: &str, cl: &Classes) -> Option<u32> {
        let k = Key::new(key, cl);
        if !k.lead.is_empty() && !k.lead.starts_with(|c| cl.is(c, APOSTROPHE)) || k.dotted.len() > 1 {
            return None;
        }
        self.index.get(&k.word.trim_end_matches(|c| !is_letter(c)).to_lowercase()).copied()
    }

    /// The readings of heteronym row at bytes at of the text with their probabilities, the likeliest first.
    pub(crate) fn choose(&self, row: u32, text: &Text, at: (usize, usize)) -> Vec<(&Packed, f64)> {
        let row = row as usize;
        let (start, end) = text.unwrapped(at);
        let mut x = self.left.run(&self.before(text, start));
        x.extend(self.right.run(&self.after(text, end)));
        x.extend(self.own.row(row));
        let h: Vec<f32> = self.hidden.times(&x).iter().map(|v| v.max(0.0)).collect();
        let (score, bias) = (self.output.times(&h), self.bias.row(row));
        let best = |r: &(Vec<usize>, Packed)| r.0.iter().map(|&o| score[o] + bias[o]).fold(f32::NEG_INFINITY, f32::max);
        let mut list: Vec<_> = self.readings[row].iter().map(|r| (&r.1, f64::from(best(r)))).collect();
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top = list[0].1;
        list.iter_mut().for_each(|x| x.1 = libm::exp(x.1 - top));
        let sum: f64 = list.iter().map(|x| x.1).sum();
        list.iter_mut().for_each(|x| x.1 /= sum);
        list
    }

    /// The rows of the words before byte at, the nearest one last.
    fn before(&self, text: &Text, mut at: usize) -> Vec<(usize, usize)> {
        let mut rows: Vec<_> = (0..self.side)
            .map(|_| {
                let end = text.back(at);
                let Some((last, c)) = text.s[..end].char_indices().next_back().filter(|_| !text.edge(end, at)) else {
                    at = 0;
                    return (0, EDGE);
                };
                let k = text.nums.partition_point(|x| x.1 < end);
                let number = text.nums.get(k).filter(|x| x.0 < end);
                at = match number {
                    Some(x) => x.0,
                    // A word that a number runs into starts after it and its hyphen (10-year-old).
                    None if is_letter(c) => {
                        let number_end = k.checked_sub(1).map_or(0, |k| text.nums[k].1);
                        let start = word_start(&text.s[..end]).max(number_end);
                        start + text.s[start..].chars().next().filter(|&c| joins(c)).map_or(0, char::len_utf8)
                    }
                    None => last,
                };
                self.rows(text, at, end, number.is_some())
            })
            .collect();
        rows.reverse();
        rows
    }

    /// The rows of the words from byte at, the nearest one last.
    fn after(&self, text: &Text, mut at: usize) -> Vec<(usize, usize)> {
        let mut rows: Vec<_> = (0..self.side)
            .map(|_| {
                let start = text.on(at);
                let Some(c) = text.s[start..].chars().next().filter(|_| !text.edge(at, start)) else {
                    at = text.s.len();
                    return (0, EDGE);
                };
                let number = text.nums.get(text.nums.partition_point(|x| x.1 <= start)).filter(|x| x.0 <= start);
                at = match number {
                    Some(x) => x.1,
                    None if is_letter(c) => start + word_end(&text.s[start..]),
                    None => start + c.len_utf8(),
                };
                self.rows(text, start, at, number.is_some())
            })
            .collect();
        rows.reverse();
        rows
    }

    /// The row of the word at bytes start..end and the one of its ending.
    fn rows(&self, text: &Text, start: usize, end: usize, number: bool) -> (usize, usize) {
        let w = &text.s[start..end];
        let low = match w {
            _ if number || w.starts_with(|c: char| c.is_ascii_digit()) => NUMBER.into(),
            "’" | "‘" => "'".into(),
            "“" | "”" => "\"".into(),
            "–" => "—".into(),
            _ => w.to_lowercase().replace('’', "'"),
        };
        let near = self.near.get(&low).copied().unwrap_or(0);
        if near == 0 && w.starts_with(char::is_uppercase) && text.inside(start) {
            return (near, NAME);
        }
        let from = low.char_indices().rev().nth(2).map_or(0, |x| x.0);
        (near, self.endings.get(&low[from..]).copied().unwrap_or(0))
    }
}

/// The text around a heteronym.
pub(crate) struct Text<'a> {
    pub(crate) s: &'a str,
    /// The written numbers of s (text/mod.rs Composed::marks).
    pub(crate) nums: &'a [(usize, usize)],
    pub(crate) classes: &'a Classes,
}

impl Text<'_> {
    /// Whether the space at bytes a..b holds a line break where a long text may be cut, which counts as the text edge.
    fn edge(&self, a: usize, b: usize) -> bool {
        (a..b).any(|i| self.s.as_bytes()[i] == b'\n' && cut_at(self.s, i, self.classes))
    }

    /// The bytes of the word at a..b with the quotes, brackets or stars around it (**read**), and with the space and
    /// the opening quote or star after it (have "arrived"). A bracket after it ends the phrase and stays out.
    fn unwrapped(&self, (a, b): (usize, usize)) -> (usize, usize) {
        let wraps = |c: char| WRAPS.contains(c);
        let (left, right) = (self.s[..a].trim_end_matches(wraps).len(), self.s[b..].trim_start_matches(wraps));
        if left < a && right.len() < self.s.len() - b {
            return (left, self.s.len() - right.len());
        }
        let next = self.s[b..].trim_start();
        let word = next.trim_start_matches(|c: char| wraps(c) && !BRACKETS.contains(c));
        let opening = next.len() < self.s.len() - b && word.starts_with(char::is_alphanumeric);
        (a, if opening && !self.edge(b, self.s.len() - next.len()) { self.s.len() - word.len() } else { b })
    }

    /// The end of the last word before byte at: whitespace and HTML tags do not count.
    fn back(&self, at: usize) -> usize {
        let mut before = self.s[..at].trim_end();
        while let Some(i) = tag_start(before) {
            before = before[..i].trim_end();
        }
        before.len()
    }

    /// The start of the next word from byte at.
    fn on(&self, at: usize) -> usize {
        let start = |i: usize| self.s.len() - self.s[i..].trim_start().len();
        let mut i = start(at);
        while let Some(e) = tag_end(self.s, i) {
            i = start(e);
        }
        i
    }

    /// Whether the word at byte start stands inside a sentence, where a capital marks a name.
    fn inside(&self, start: usize) -> bool {
        let before = &self.s[..self.back(start)];
        before.ends_with(|c| !OPENS.contains(c)) && !self.edge(before.len(), start)
    }
}

/// Whether c joins two letters into one word (don't, well-known).
fn joins(c: char) -> bool {
    matches!(c, '\'' | '’' | '-')
}

/// The first byte of the word that ends at the end of t: letters joined by single joins.
fn word_start(t: &str) -> usize {
    let mut at = t.len();
    loop {
        at = t[..at].trim_end_matches(is_letter).len();
        match t[..at].strip_suffix(joins) {
            Some(rest) if rest.ends_with(is_letter) => at = rest.len(),
            _ => return at,
        }
    }
}

/// The byte after the word that starts at the start of t (word_start).
fn word_end(t: &str) -> usize {
    let mut rest = t;
    loop {
        rest = rest.trim_start_matches(is_letter);
        match rest.strip_prefix(joins) {
            Some(r) if r.starts_with(is_letter) => rest = r,
            _ => return t.len() - rest.len(),
        }
    }
}
