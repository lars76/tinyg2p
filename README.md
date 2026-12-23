# tinyg2p

Fast, small and accurate text to IPA, for Python, JavaScript and Rust. Each language is one small model file. For most
languages the model is a conditional random field, a statistical model that picks the speech sounds (phones) and the
stressed syllable of a word together. English and Portuguese add a small neural network for words with several readings,
such as read and record, which looks at the words around them. Chinese, Cantonese and Japanese have no spaces between
words. Their models split the text into words of a word list, then pick the reading of each word by the characters
around it. Try it in the browser: [lars76.github.io/tinyg2p](https://lars76.github.io/tinyg2p/).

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
- Rust 1.88 or newer. The feature `models` puts the models into the binary (4.2 MB).

## Use

```python
from tinyg2p import G2P

G2P("de-DE").ipa("Die Bundesregierung plant 2025 neue Gesetze.")
# 'diː ˈbʊndəsʁeɡiːʁʊŋ ˈplaːnt ˈtsvaɪtaʊzəntfʏnfʊnttsvantsɪç ˈnɔʏə ɡəˈzɛtsə.'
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
G2P("zh-CN").ipa("他用iPhone给我发了一条微信。")
# 'tʰa˥ jʊŋ˥˩ ˈaɪfoʊn keɪ˧˥ wo˨˩˦ fa˥ lɤ i˥˩ tʰjaʊ˧˥ weɪ˥ɕin˥˩。'
G2P("yue").ipa("我哋今日去飲茶。")
# 'ŋɔ˩˧tei˨ kɐm˥jɐt˨ hɵy˧ jɐm˧˥tsʰa˨˩。'
G2P("ja-JP").ipa("今日は良い天気ですね。")
# 'kjoː wa joi teɴki desɯ ne。'

G2P("en-US").read("I read it.", k=3)[1]
# Word(start=2, end=6, ipa='ˈɹɛd', phones=('ˈ', 'ɹ', 'ɛ', 'd'), p=0.887..., alternatives=(
#   Word(start=2, end=6, ipa='ˈɹiːd', phones=('ˈ', 'ɹ', 'iː', 'd'), p=0.112..., alternatives=()),))
```

```js
import { G2P } from "tinyg2p";

const g2p = await G2P.load("en-US");
g2p.ipa("The CEO bought an old guitar in the USA.");
// 'ðə siːiːˈoʊ ˈbɔt ən ˈoʊld ɡɪˈtɑɹ ɪn ðə juːɛsˈeɪ.'
g2p.read("I read it.", 3);
// [{start: 0, end: 1, ipa: 'aɪ', phones: ['aɪ'], p: 1, alternatives: []},
//  {start: 2, end: 6, ipa: 'ˈɹɛd', ..., p: 0.887..., alternatives: [{ipa: 'ˈɹiːd', ...}]}, ...]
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
// ˈɹɛd 0.887
// ˈɹiːd 0.113
```

- `ipa` replaces each word and number with its phones. `ˈ` marks the stressed syllable (none in French, Korean, Chinese,
  Cantonese and Japanese). Mandarin and Cantonese mark each tone with tone letters (`˥˩`). Punctuation and words it
  cannot read, such as words in another script, stay as written. The dot of an abbreviation inside a sentence is
  dropped (Dr. Müller). A reading can depend on the words around it (les enfants `lez ɑ̃fɑ̃`). In `zh-CN`, `yue` and
  `ja-JP`, `ipa` puts a space between two words that touch.
- `read` gives one `Word` per word or number. `phones` has one item per sound, plus `ˈ`, the tone letters of a syllable
  as one item, and a space between the words of a number.
- `p` is the model's probability of the reading. It is 1.0 where no model chose: exception words, numbers and
  abbreviations read letter by letter (USA). `read(s, k)` adds up to k - 1 alternatives, most probable first, for k
  from 1 to 100. The first reading is always the one `ipa` gives. In `zh-CN`, `yue` and `ja-JP`, `p` is always 1.0 and
  there are no alternatives.
- `start` and `end` count characters in Python, UTF-16 units in JavaScript (as `text.slice` does) and bytes in Rust (as
  `&text[start..end]` does).

## Languages

| Tag | Variety | Model | Exception words | Load |
|---|---|---|---|---|
| `de-DE` | Standard German | 300 kB | 3,534 | 19 ms |
| `en-US` | General American | 362 kB | 3,109 | 22 ms |
| `en-GB` | Standard Southern British | 383 kB | 3,937 | 26 ms |
| `fr-FR` | Parisian standard | 80 kB | 2,270 | 5.1 ms |
| `es-ES` | Castilian Spanish | 31 kB | 1,944 | 1.6 ms |
| `it-IT` | Standard Italian (DiPI, modern) | 88 kB | 4,065 | 4.1 ms |
| `pt-BR` | Brazilian Portuguese (São Paulo and Rio news speech) | 62 kB | 2,230 | 2.4 ms |
| `ko-KR` | Standard Korean (표준 발음법) | 73 kB | 325 | 5.0 ms |
| `zh-CN` | Standard Mandarin (普通话), simplified characters | 764 kB | none | 87 ms |
| `yue` | Hong Kong Cantonese, traditional characters | 619 kB | none | 88 ms |
| `ja-JP` | Standard Japanese (Tokyo) | 1,455 kB | none | 443 ms |

Exception words are read from a list instead of the model. Load is the time of the first `G2P(lang)` in a new Python
process, the median of 7 runs on an AMD Ryzen 9 8945HS.

`zh-CN` and `yue` read Latin words as English, `zh-CN` with the `en-US` model and `yue` with the `en-GB` model: iPhone
is `ˈaɪfoʊn` in `zh-CN`. A lone letter reads as its name (A股 `ˈeɪ ku˨˩˦`). `ja-JP` and `ko-KR` say Latin words as
Japanese and Korean speakers do: ATM is `eːtiːemɯ` (エーティーエム), iPhone `aiɸoɴ` (アイフォン), LG에서 `elt͈ɕiesʌ`. This
covers common words and abbreviations. Other Latin words stay as written.

`zh-CN` also reads traditional characters (沒有 as 没有), `yue` simplified characters (话 as 話) and `ja-JP` old kanji
forms (國 as 国).

### Numbers

Every model reads digits as the words a speaker says: amounts, years, dates, times, ordinals, money, signs and units
after a number. `$3.50` reads `ˈθɹiː ˈdɑləɹz ənd ˈfɪfti ˈsɛnts`, `am 18.06.2023` reads `am ˈaxtseːntən ˈjuːni
ˈtsvaɪtaʊzəntdʁaɪʊnttsvantsɪç`, `2个人` reads `ljaŋ˨˩˦ kɤ˥˩ʐən˧˥` and `3月末` reads `saɴɡatsɯmatsɯ`. Phone numbers and
codes read digit by digit. English reads `2½` as two and a half. Other fractions (`1/2`) and powers (`x²`) stay as
written. `read` gives each number as one `Word`.

## Accuracy

Words read wrong per 100 words of the bench (described below), the best per language in bold. A word is wrong when its
phones or its stressed syllable differ from the reference reading. Only the phones are scored in French and Korean,
which mark no stress, and in cells marked *, where the other system marks stress on under a quarter of the words.
Differences of notation are not counted (`judge` in `benchmark/score.py`). An empty cell means the system does not
support the language.

| | de-DE | en-US | en-GB | fr-FR | es-ES | it-IT | pt-BR | ko-KR | zh-CN | yue | ja-JP |
|---|---|---|---|---|---|---|---|---|---|---|---|
| pyopenjtalk-plus |  |  |  |  |  |  |  |  |  |  | 0.83 |
| tinyg2p | **2.04** | **1.42** | **1.44** | **1.01** | **0.69** | **1.41** | **1.22** | **0.40** | **0.74** | **1.29** | **0.71** |
| pyopenjtalk |  |  |  |  |  |  |  |  |  |  | 1.22 |
| ToJyutping |  |  |  |  |  |  |  |  |  | 1.95 |  |
| pypinyin |  |  |  |  |  |  |  |  | 2.50 |  |  |
| g2pM |  |  |  |  |  |  |  |  | 3.56 |  |  |
| DeepPhonemizer |  | 3.64* |  |  |  |  |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  |  | 4.16 |  |  |  |
| g2pW |  |  |  |  |  |  |  |  | 4.27 |  |  |
| misaki |  | 3.74 | 6.52 |  |  |  |  | 7.37 | 2.74 |  |  |
| g2p_en |  | 5.61 |  |  |  |  |  |  |  |  |  |
| PyCantonese |  |  |  |  |  |  |  |  |  | 5.73 |  |
| g2pK2 (word by word) |  |  |  |  |  |  |  | 6.94 |  |  |  |
| espeak-ng | 14.41 | 6.84 | 7.07 | 4.08 | 1.71 | 6.15 | 15.72 | 13.49 | 3.29 | 7.50 |  |
| KoG2P |  |  |  |  |  |  |  | 9.01 |  |  |  |
| gruut | 25.18* | 6.06 |  | 4.29 | 1.89* | 26.24 | 21.79* |  |  |  |  |
| CharsiuG2P | 33.44 | 12.90 | 16.22 | 6.95 | 10.99* | 7.98* | 23.84* | 14.33 | 19.73 | 10.02 | 12.44 |
| epitran | 38.50* |  |  | 32.84 | 10.95* | 25.11* | 75.16* | 19.57 |  |  |  |

The bench has 502 sentences per language: 250 random sentences of the Leipzig Corpora Collection (CC BY 4.0) and 21
from each of 12 Wikipedia articles on varied topics (CC BY-SA 4.0). Korean uses 502 Leipzig sentences. The bench,
its scripts and the versions of the other systems are in
[`benchmark/`](https://github.com/lars76/tinyg2p/tree/main/benchmark), where you can score your own system.

In `zh-CN`, `yue` and `ja-JP` a word is a word of the bench's own segmentation, such as 北京大学 or the particle の. An
output is matched to these words by its phones, so other word boundaries cost nothing. Tones count: a syllable with the
wrong tone makes its word wrong. `score.py` forgives readings that the standard sources treat as the same: the Mandarin
third tone and 一 and 不 written with or without their tone changes, 谁 as shéi or shuí, 个 neutral or in tone 4 after
another syllable, and Japanese long vowels written as kana spell them (ou for oː, ei for eː). Leipzig has no Cantonese,
so the first 250 `yue` sentences are traditional-script Chinese news and Wikipedia lines, written in Standard Written
Chinese and read in Cantonese, and the 252 Wikipedia sentences come from the Cantonese Wikipedia. The `ja-JP` model was
distilled from pyopenjtalk-plus, and the `ja-JP` gold follows the kana of OpenJTalk, so this bench favours both.

## Speed

`ipa` on the bench in words per second, one thread, model loaded, empty cache, the fastest in bold. `read` takes 1.4
to 1.9 times as long, as it also computes p, and `read(s, 3)` 1.8 to 3.5 times. One `ipa` call on the English bench
repeated to 20 million words, one sentence per line, takes 2.3 s on all cores, most of them cache hits. The npm
package is 1.0 to 1.5 times slower than the Python one. Measured on an AMD Ryzen 9 8945HS.

| | de-DE | en-US | en-GB | fr-FR | es-ES | it-IT | pt-BR | ko-KR | zh-CN | yue | ja-JP |
|---|---|---|---|---|---|---|---|---|---|---|---|
| pyopenjtalk-plus |  |  |  |  |  |  |  |  |  |  | 28k |
| tinyg2p | 124k | **233k** | **207k** | **242k** | 346k | **290k** | **267k** | 161k | **641k** | 666k | **590k** |
| pyopenjtalk |  |  |  |  |  |  |  |  |  |  | 109k |
| ToJyutping |  |  |  |  |  |  |  |  |  | **905k** |  |
| pypinyin |  |  |  |  |  |  |  |  | 113k |  |  |
| g2pM |  |  |  |  |  |  |  |  | 14k |  |  |
| DeepPhonemizer |  | 5k |  |  |  |  |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  |  | 2k |  |  |  |
| g2pW |  |  |  |  |  |  |  |  | 40 |  |  |
| misaki |  | 10k | 10k |  |  |  |  | 2k | 55k |  |  |
| g2p_en |  | 14k |  |  |  |  |  |  |  |  |  |
| PyCantonese |  |  |  |  |  |  |  |  |  | 226k |  |
| g2pK2 (word by word) |  |  |  |  |  |  |  | 144 |  |  |  |
| espeak-ng | **180k** | 139k | 140k | 191k | **464k** | 246k | 188k | **348k** | 57k | 235k |  |
| KoG2P |  |  |  |  |  |  |  | 8k |  |  |  |
| gruut | 25 | 124 |  | 145 | 26 | 181 | 500 |  |  |  |  |
| CharsiuG2P | 20 | 26 | 25 | 28 | 31 | 27 | 25 | 11 | 23 | 37 | 36 |
| epitran | 28k |  |  | 36k | 125k | 90k | 62k | 23k |  |  |  |

## License

MIT, see [LICENSE](https://github.com/lars76/tinyg2p/blob/main/LICENSE).

