# tinyg2p

Fast, small and accurate text to IPA for 11 languages, in Python, JavaScript and Rust. Each language is one small model
file: a conditional random field that reads words by their letters, weighted features that choose between the readings
of a word by the words around it (I read it, to read), or both. Try it in the browser:
[lars76.github.io/tinyg2p](https://lars76.github.io/tinyg2p/).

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
- Rust 1.88 or newer. The feature `models` puts the models into the binary (4.7 MB).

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
# 'a siˈdadʒi dʒi ˈsɐ̃w ˈpawlu ˈtẽj ˈmũjtuz adʒivoˈɡadus.'
G2P("ko-KR").ipa("내일 학교에 갈 수 있어요.")
# 'nɛil hakk͈joe kal s͈u is͈ʌjo.'
G2P("zh-CN").ipa("他用iPhone给我发了一条微信。")
# 'tʰa˥ jʊŋ˥˩ ˈaɪfoʊn keɪ˧˥ wo˨˩˦ fa˥ lɤ i˥˩ tʰjaʊ˧˥ weɪ˥ɕin˥˩。'
G2P("yue-HK").ipa("我哋今日去飲茶。")
# 'ŋɔ˩˧tei˨ kɐm˥jɐt˨ hɵy˧ jɐm˧˥tsʰa˨˩。'
G2P("ja-JP").ipa("今日は良い天気ですね。")
# 'kjoː wa joi teɴki desɯ ne。'

G2P("en-US").read("I read it.", k=3)[1]
# Word(start=2, end=6, ipa='ˈɹɛd', phones=('ˈ', 'ɹ', 'ɛ', 'd'), p=0.952..., alternatives=(
#   Word(start=2, end=6, ipa='ˈɹiːd', phones=('ˈ', 'ɹ', 'iː', 'd'), p=0.047..., alternatives=()),))
```

```js
import { G2P } from "tinyg2p";

const g2p = await G2P.load("en-US");
g2p.ipa("The CEO bought an old guitar in the USA.");
// 'ðə siːiːˈoʊ ˈbɔt ən ˈoʊld ɡɪˈtɑɹ ɪn ðə juːɛsˈeɪ.'
g2p.read("I read it.", 3);
// [{start: 0, end: 1, ipa: 'aɪ', phones: ['aɪ'], p: 1, alternatives: []},
//  {start: 2, end: 6, ipa: 'ˈɹɛd', ..., p: 0.952..., alternatives: [{ipa: 'ˈɹiːd', ...}]}, ...]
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
// ˈɹɛd 0.953
// ˈɹiːd 0.047
```

- `ipa` replaces each word and number with its phones. `ˈ` marks the stressed syllable (none in French, Korean, Chinese,
  Cantonese and Japanese). Mandarin and Cantonese mark each tone with tone letters (`˥˩`). Punctuation and words it
  cannot read, such as words in another script, stay as written. The dot of an abbreviation inside a sentence is
  dropped (Dr. Müller). A reading can depend on the words around it (les enfants `lez ɑ̃fɑ̃`). In `zh-CN`, `yue-HK` and
  `ja-JP`, `ipa` puts a space between two words that touch.
- `read` gives one `Word` per word or number. `phones` has one item per sound, plus `ˈ`, the tone letters of a syllable
  as one item, and a space between the words of a number.
- `p` is how likely the reading is right, from 0 to 1. It is 1.0 where nothing was guessed: exception words, words with
  one reading in a word list, numbers and letters read by name (USA). For a word that a rule reads by its context, it is
  how often the rule was right in labelled sentences. `read(s, k)` adds up to k - 1 alternatives, most
  probable first, for k from 1 to 100. The first reading is always the one `ipa` gives.
- `start` and `end` count characters in Python, UTF-16 units in JavaScript (as `text.slice` does) and bytes in Rust (as
  `&text[start..end]` does).

## Languages

| Tag | Variety | Model | Exception words | Load |
|---|---|---|---|---|
| `de-DE` | Standard German | 384 kB | 5,585 | 22 ms |
| `en-US` | General American | 498 kB | 7,286 | 26 ms |
| `en-GB` | Standard Southern British | 512 kB | 7,553 | 27 ms |
| `fr-FR` | Parisian standard | 130 kB | 3,954 | 7.8 ms |
| `es-ES` | Castilian Spanish | 45 kB | 2,718 | 3.3 ms |
| `it-IT` | Standard Italian (DiPI, modern) | 123 kB | 4,432 | 6.8 ms |
| `pt-BR` | Brazilian Portuguese (São Paulo and Rio news speech) | 91 kB | 2,780 | 5.1 ms |
| `ko-KR` | Standard Korean (표준 발음법) | 84 kB | 1,401 | 7.8 ms |
| `zh-CN` | Standard Mandarin (普通话) | 712 kB | none | 65 ms |
| `yue-HK` | Hong Kong Cantonese | 620 kB | none | 71 ms |
| `ja-JP` | Standard Japanese (Tokyo) | 1,513 kB | none | 260 ms |

Exception words are read from a list instead of the model. `zh-CN`, `yue-HK` and `ja-JP` read every word from a word
list, so they need none. Load is the time of the first `G2P(lang)` in a new Python process, the median of 7 runs on an
AMD Ryzen 9 8945HS.

`zh-CN` and `yue-HK` read Latin words as English: iPhone is `ˈaɪfoʊn` in `zh-CN`. `ja-JP` and `ko-KR` say common Latin
words and abbreviations as Japanese and Korean speakers do: iPhone is `aiɸoɴ` in `ja-JP`. Other Latin words stay as
written.

Numbers, dates, times and money are read as words: `$3.50` is `ˈθɹiː ˈdɑləɹz ənd ˈfɪfti ˈsɛnts`. Fractions (`1/2`) and
powers (`x²`) stay as written.

## Accuracy

Words read wrong per 100 words, the best per language in bold. A word is wrong when its phones or its stressed syllable
differ from the reference reading. French, Korean and the cells marked * are scored without stress. Differences of
notation are not counted. An empty cell means the system does not support the language.

| | de-DE | en-US | en-GB | fr-FR | es-ES | it-IT | pt-BR | ko-KR | zh-CN | yue-HK | ja-JP |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tinyg2p | **1.72** | **1.28** | **1.22** | **0.85** | **0.61** | **1.20** | **0.89** | **0.37** | **0.74** | **1.26** | **0.68** |
| pyopenjtalk-plus |  |  |  |  |  |  |  |  |  |  | 0.83 |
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

The bench has 502 sentences per language from news and Wikipedia. It is in
[`benchmark/`](https://github.com/lars76/tinyg2p/tree/main/benchmark), where you can score your own system. The `ja-JP`
model was trained on readings of pyopenjtalk-plus, so the `ja-JP` bench favours both.

## Speed

Words per second of `ipa` on one thread of an AMD Ryzen 9 8945HS, the fastest in bold. `read` takes 1.6 to 2.1 times as
long, and the npm package 1.1 to 1.4 times.

| | de-DE | en-US | en-GB | fr-FR | es-ES | it-IT | pt-BR | ko-KR | zh-CN | yue-HK | ja-JP |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tinyg2p | 122k | **218k** | **202k** | **276k** | 397k | **294k** | **300k** | 176k | **630k** | 605k | **508k** |
| pyopenjtalk-plus |  |  |  |  |  |  |  |  |  |  | 28k |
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
| espeak-ng | **190k** | 146k | 145k | 205k | **484k** | 263k | 194k | **351k** | 60k | 249k |  |
| KoG2P |  |  |  |  |  |  |  | 8k |  |  |  |
| gruut | 25 | 124 |  | 145 | 26 | 181 | 500 |  |  |  |  |
| CharsiuG2P | 20 | 26 | 25 | 28 | 31 | 27 | 25 | 11 | 23 | 37 | 36 |
| epitran | 28k |  |  | 36k | 125k | 90k | 62k | 23k |  |  |  |

## License

MIT, see [LICENSE](https://github.com/lars76/tinyg2p/blob/main/LICENSE).

