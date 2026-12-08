# tinyg2p

Fast, small and accurate text to IPA, for Python, JavaScript and Rust. Each language is one small statistical model (a
conditional random field) that picks the speech sounds (phones) and the stressed syllable of a word together. Try it in
the browser: [lars76.github.io/tinyg2p](https://lars76.github.io/tinyg2p/).

## Install

```sh
pip install tinyg2p
npm install tinyg2p
cargo add tinyg2p --features models
```

- Python 3.10 or newer, with wheels for Linux, macOS and Windows.
- npm: browsers and Node 20.19 or newer, through WebAssembly. Vite 8 and webpack 5 bundle it as is. Older Vite needs
  `optimizeDeps: { exclude: ["tinyg2p"] }`. With esbuild or Rollup, copy `node_modules/tinyg2p/pkg` and `models` next
  to the bundle.
- Rust 1.88 or newer. The feature `models` puts the models into the binary (0.8 MB).

## Use

```python
from tinyg2p import G2P

G2P("de-DE").ipa("Die Bundesregierung plant 2025 neue Gesetze.")
# 'diː ˈbʊndəsʁeɡiːʁʊŋ ˈplaːnt 2025 ˈnɔʏə ɡəˈzɛtsə.'
G2P("en-US").ipa("The CEO bought an old guitar in the USA.")
# 'ðə siːiːˈoʊ ˈbɔt ən ˈoʊld ɡɪˈtɑɹ ɪn ðə juːɛsˈeɪ.'
G2P("fr-FR").ipa("Les enfants ont un grand appartement.")
# 'lez ɑ̃fɑ̃ ɔ̃ ɛ̃ ɡʁɑ̃t apaʁtəmɑ̃.'
G2P("es-ES").ipa("La Organización Mundial de la Salud publicó el informe.")
# 'la oɾɡaniθaˈθjon munˈdjal de la saˈlud publiˈko el inˈfoɾme.'
G2P("it-IT").ipa("Il presidente ha visitato la nuova biblioteca di Milano.")
# 'il presiˈdɛnte ˈa viziˈtato la ˈnwɔva bibljoˈtɛka di miˈlano.'
G2P("pt-BR").ipa("A cidade de São Paulo tem muitos advogados.")
# 'a siˈdadʒi dʒi ˈsɐ̃w ˈpawlu ˈtẽj ˈmũjtus adʒivoˈɡadus.'
G2P("ko-KR").ipa("내일 학교에 갈 수 있어요.")
# 'nɛil hakk͈joe kal s͈u is͈ʌjo.'

G2P("en-US").read("I read it.", k=3)[1]
# Word(start=2, end=6, ipa='ˈɹiːd', phones=('ˈ', 'ɹ', 'iː', 'd'), p=0.890..., alternatives=(
#   Word(start=2, end=6, ipa='ˈɹɛd', phones=('ˈ', 'ɹ', 'ɛ', 'd'), p=0.073..., alternatives=()),
#   Word(start=2, end=6, ipa='ˈɹiːæd', phones=('ˈ', 'ɹ', 'iː', 'æ', 'd'), p=0.016..., alternatives=())))
```

```js
import { G2P } from "tinyg2p";

const g2p = await G2P.load("en-US");
g2p.ipa("The CEO bought an old guitar in the USA.");
// 'ðə siːiːˈoʊ ˈbɔt ən ˈoʊld ɡɪˈtɑɹ ɪn ðə juːɛsˈeɪ.'
g2p.read("I read it.", 3);
// [{start: 0, end: 1, ipa: 'aɪ', phones: ['aɪ'], p: 1, alternatives: []},
//  {start: 2, end: 6, ipa: 'ˈɹiːd', ..., p: 0.890..., alternatives: [{ipa: 'ˈɹɛd', ...}, {ipa: 'ˈɹiːæd', ...}]}, ...]
```

```rust
let g2p = tinyg2p::Reader::language("en-US")?;
g2p.ipa("The CEO bought an old guitar in the USA.");
// "ðə siːiːˈoʊ ˈbɔt ən ˈoʊld ɡɪˈtɑɹ ɪn ðə juːɛsˈeɪ."
let word = &g2p.read("I read it.", 3)?[1];
println!("{} {:.3}", word.reading.ipa(), word.reading.p);
for a in &word.alternatives {
    println!("{} {:.3}", a.ipa(), a.p);
}
// ˈɹiːd 0.891
// ˈɹɛd 0.074
// ˈɹiːæd 0.016
```

- `ipa` replaces each word with its phones. `ˈ` marks the stressed syllable (none in French and Korean). Numbers,
  punctuation and words it cannot read, such as words in another script, stay as written. A word can depend on the
  next one (les enfants `lez ɑ̃fɑ̃`).
- `read` gives one `Word` per word. `phones` has one item per sound, plus `ˈ`.
- `p` is the model's probability of the reading, 1.0 for exception words and abbreviations read letter by letter
  (USA). `read(s, k)` adds up to k - 1 alternatives, most probable first, for k from 1 to 100. The first reading is
  always the one `ipa` gives.
- `start` and `end` count characters in Python, UTF-16 units in JavaScript (as `text.slice` does) and bytes in Rust (as
  `&text[start..end]` does).

## Languages

| Tag | Variety | Model | Exception words | Load |
|---|---|---|---|---|
| `de-DE` | Standard German | 277 kB | 2,631 | 16 ms |
| `en-US` | General American | 291 kB | 2,330 | 16 ms |
| `fr-FR` | Parisian standard | 65 kB | 1,542 | 4.0 ms |
| `es-ES` | Castilian Spanish | 17 kB | 1,210 | 1.4 ms |
| `it-IT` | Standard Italian (DiPI, modern) | 59 kB | 2,328 | 3.4 ms |
| `pt-BR` | Brazilian Portuguese (São Paulo and Rio news speech) | 28 kB | 645 | 1.8 ms |
| `ko-KR` | Standard Korean (표준 발음법) | 44 kB | 130 | 3.5 ms |

Exception words are read from a list instead of the model. Load is the time of the first `G2P(lang)` in a new Python
process, the median of 25 runs on an AMD Ryzen 9 8945HS.

## Accuracy

Words read wrong per 100 words of the bench (described below), the best per language in bold. A word is wrong when its
phones or its stressed syllable differ from the reference reading. Only the phones are scored in French and Korean,
which mark no stress, and in cells marked *, where the other system marks stress on under a quarter of the words.
Differences of notation are not counted (`judge` in `benchmark/score.py`). An empty cell means the system does not
support the language.

| | de-DE | en-US | fr-FR | es-ES | it-IT | pt-BR | ko-KR |
|---|---|---|---|---|---|---|---|
| tinyg2p | **2.24** | **1.35** | **1.16** | **0.97** | **1.84** | **1.70** | **0.69** |
| DeepPhonemizer |  | 3.46* |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  | 4.18 |
| g2p_en |  | 5.30 |  |  |  |  |  |
| misaki |  | 3.99 |  |  |  |  | 7.36 |
| g2pK2 (word by word) |  |  |  |  |  |  | 6.91 |
| KoG2P |  |  |  |  |  |  | 8.98 |
| espeak-ng | 14.44 | 6.78 | 4.65 | 1.74 | 6.19 | 16.45 | 13.49 |
| gruut | 25.21* | 6.12 | 4.40 | 1.90* | 26.26 | 21.80* |  |
| CharsiuG2P | 33.43 | 12.79 | 7.02 | 11.00* | 8.61* | 23.89* | 14.30 |
| epitran | 38.72* |  | 32.86 | 10.95* | 25.13* | 75.80* | 19.53 |

The bench has 502 sentences per language: 250 random sentences of the Leipzig Corpora Collection (CC BY 4.0) and 21
from each of 12 Wikipedia articles on varied topics (CC BY-SA 4.0). Korean uses 502 Leipzig sentences. The bench,
its scripts and the versions of the other systems are in
[`benchmark/`](https://github.com/lars76/tinyg2p/tree/main/benchmark), where you can score your own system.

## Speed

`ipa` on the bench in words per second, one thread, model loaded, empty cache, the fastest in bold. `read` takes 1.3
to 1.6 times as long, as it also computes p, and `read(s, 3)` 2.2 to 3.5 times. One `ipa` call on the English bench
repeated to 20 million words takes 1.9 s on all cores, most of them cache hits. The npm package is about 1.4 times
slower than the Python one. Measured on an AMD Ryzen 9 8945HS.

| | de-DE | en-US | fr-FR | es-ES | it-IT | pt-BR | ko-KR |
|---|---|---|---|---|---|---|---|
| tinyg2p | 116k | **247k** | **258k** | 352k | **301k** | **286k** | 170k |
| DeepPhonemizer |  | 4k |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  | 2k |
| g2p_en |  | 11k |  |  |  |  |  |
| misaki |  | 10k |  |  |  |  | 2k |
| g2pK2 (word by word) |  |  |  |  |  |  | 143 |
| KoG2P |  |  |  |  |  |  | 8k |
| espeak-ng | **171k** | 134k | 181k | **444k** | 239k | 177k | **356k** |
| gruut | 25 | 126 | 154 | 26 | 183 | 169 |  |
| CharsiuG2P | 19 | 24 | 25 | 30 | 25 | 22 | 11 |
| epitran | 26k |  | 33k | 123k | 89k | 59k | 23k |

## License

MIT, see [LICENSE](https://github.com/lars76/tinyg2p/blob/main/LICENSE).

