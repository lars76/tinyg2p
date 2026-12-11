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
- Rust 1.88 or newer. The feature `models` puts the models into the binary (1.1 MB).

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
# Word(start=2, end=6, ipa='ˈɹiːd', phones=('ˈ', 'ɹ', 'iː', 'd'), p=0.876..., alternatives=(
#   Word(start=2, end=6, ipa='ˈɹɛd', phones=('ˈ', 'ɹ', 'ɛ', 'd'), p=0.058..., alternatives=()),
#   Word(start=2, end=6, ipa='ˈɹiːæd', phones=('ˈ', 'ɹ', 'iː', 'æ', 'd'), p=0.029..., alternatives=())))
```

```js
import { G2P } from "tinyg2p";

const g2p = await G2P.load("en-US");
g2p.ipa("The CEO bought an old guitar in the USA.");
// 'ðə siːiːˈoʊ ˈbɔt ən ˈoʊld ɡɪˈtɑɹ ɪn ðə juːɛsˈeɪ.'
g2p.read("I read it.", 3);
// [{start: 0, end: 1, ipa: 'aɪ', phones: ['aɪ'], p: 1, alternatives: []},
//  {start: 2, end: 6, ipa: 'ˈɹiːd', ..., p: 0.876..., alternatives: [{ipa: 'ˈɹɛd', ...}, {ipa: 'ˈɹiːæd', ...}]}, ...]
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
// ˈɹiːd 0.877
// ˈɹɛd 0.058
// ˈɹiːæd 0.030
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
| `de-DE` | Standard German | 279 kB | 2,726 | 23 ms |
| `en-US` | General American | 296 kB | 2,346 | 26 ms |
| `en-GB` | Standard Southern British | 317 kB | 3,156 | 23 ms |
| `fr-FR` | Parisian standard | 67 kB | 1,562 | 5.3 ms |
| `es-ES` | Castilian Spanish | 18 kB | 1,253 | 1.6 ms |
| `it-IT` | Standard Italian (DiPI, modern) | 62 kB | 2,521 | 4.2 ms |
| `pt-BR` | Brazilian Portuguese (São Paulo and Rio news speech) | 29 kB | 699 | 2.5 ms |
| `ko-KR` | Standard Korean (표준 발음법) | 50 kB | 226 | 4.7 ms |

Exception words are read from a list instead of the model. Load is the time of the first `G2P(lang)` in a new Python
process, the median of 7 runs on an AMD Ryzen 9 8945HS.

## Accuracy

Words read wrong per 100 words of the bench (described below), the best per language in bold. A word is wrong when its
phones or its stressed syllable differ from the reference reading. Only the phones are scored in French and Korean,
which mark no stress, and in cells marked *, where the other system marks stress on under a quarter of the words.
Differences of notation are not counted (`judge` in `benchmark/score.py`). An empty cell means the system does not
support the language.

| | de-DE | en-US | en-GB | fr-FR | es-ES | it-IT | pt-BR | ko-KR |
|---|---|---|---|---|---|---|---|---|
| tinyg2p | **2.07** | **1.47** | **1.45** | **1.05** | **0.76** | **1.39** | **1.44** | **0.43** |
| DeepPhonemizer |  | 3.64* |  |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  |  | 4.18 |
| g2p_en |  | 5.61 |  |  |  |  |  |  |
| misaki |  | 3.75 | 6.53 |  |  |  |  | 7.39 |
| g2pK2 (word by word) |  |  |  |  |  |  |  | 6.94 |
| espeak-ng | 14.41 | 6.85 | 7.08 | 4.08 | 1.71 | 6.15 | 15.72 | 13.53 |
| KoG2P |  |  |  |  |  |  |  | 9.01 |
| gruut | 25.18* | 6.07 |  | 4.29 | 1.89* | 26.24 | 21.79* |  |
| CharsiuG2P | 33.44 | 12.90 | 16.22 | 6.95 | 10.99* | 7.98* | 23.84* | 14.33 |
| epitran | 38.50* |  |  | 32.84 | 10.95* | 25.11* | 75.16* | 19.57 |

The bench has 502 sentences per language: 250 random sentences of the Leipzig Corpora Collection (CC BY 4.0) and 21
from each of 12 Wikipedia articles on varied topics (CC BY-SA 4.0). Korean uses 502 Leipzig sentences. The bench,
its scripts and the versions of the other systems are in
[`benchmark/`](https://github.com/lars76/tinyg2p/tree/main/benchmark), where you can score your own system.

## Speed

`ipa` on the bench in words per second, one thread, model loaded, empty cache, the fastest in bold. `read` takes 1.25
to 1.5 times as long, as it also computes p, and `read(s, 3)` 1.8 to 3.3 times. One `ipa` call on the English bench
repeated to 20 million words takes 1.3 s on all cores, most of them cache hits. The npm package is 1.3 to 1.5 times
slower than the Python one. Measured on an AMD Ryzen 9 8945HS.

| | de-DE | en-US | en-GB | fr-FR | es-ES | it-IT | pt-BR | ko-KR |
|---|---|---|---|---|---|---|---|---|
| tinyg2p | 110k | **210k** | **190k** | **231k** | 340k | **262k** | **258k** | 148k |
| DeepPhonemizer |  | 4k |  |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  |  | 2k |
| g2p_en |  | 16k |  |  |  |  |  |  |
| misaki |  | 10k | 10k |  |  |  |  | 2k |
| g2pK2 (word by word) |  |  |  |  |  |  |  | 147 |
| espeak-ng | **188k** | 143k | 146k | 203k | **454k** | 246k | 174k | **332k** |
| KoG2P |  |  |  |  |  |  |  | 8k |
| gruut | 27 | 134 |  | 157 | 27 | 188 | 527 |  |
| CharsiuG2P | 19 | 25 | 24 | 27 | 32 | 28 | 24 | 10 |
| epitran | 27k |  |  | 35k | 126k | 91k | 60k | 23k |

## License

MIT, see [LICENSE](https://github.com/lars76/tinyg2p/blob/main/LICENSE).

