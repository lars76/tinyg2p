# tinyg2p

Fast, small and accurate multilingual grapheme-to-phoneme conversion: text to IPA. A compiled Rust core with no Python
dependencies. Each language is one conditional random field over the letters of a word. It picks the stressed vowel and
the phones of every letter in one joint decision. It is more accurate than the other systems we tested.

## Install

```sh
pip install tinyg2p
```

Python 3.10 or newer, also the free-threaded builds 3.14t and newer. Wheels exist for Linux (x86_64 and aarch64, glibc
and musl), macOS (Apple silicon, Intel) and Windows (x64, arm64). On other platforms pip builds from source, which needs
a Rust toolchain 1.88 or newer.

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

G2P("de-DE").read("Das Krankenhaus ist groß.")
# [Word(start=0, end=3, ipa='das', phones=('d', 'a', 's')),
#  Word(start=4, end=15, ipa='ˈkʁaŋkənhaʊs', phones=('ˈ', 'k', 'ʁ', ...)), ...]
```

`ipa` returns the text with each word replaced by its phones. `ˈ` marks the stressed syllable. Numbers, punctuation
and words that cannot be read stay as written. French and Korean output has no `ˈ`: French stress falls on the last
vowel of a phrase, and Korean has no word stress. A word can change before the next one when no punctuation separates
them (les enfants `lez ɑ̃fɑ̃`, 갈 수 `kal s͈u`).

`read` returns one `Word` per word read. It holds the character offsets in the text (`start`, `end`) and the phones as a
tuple (`phones`), one item per sound. `ˈ` is an item of its own. A German or English diphthong is one item (`aɪ`), in
the other languages it is a vowel and a glide (`a`, `j`). `tʃ` and `dʒ` are one item, and so are `ts` in German and
Italian and a Korean tense or aspirated consonant (`t͈ɕ`, `kʰ`). In French `tʃ` is two items (`t`, `ʃ`). A long
consonant is two items (`t` `t` in Italian fatto).

## Languages

| Tag | Variety | Model | Exception words | Load |
|---|---|---|---|---|
| `de-DE` | Standard German | 277 kB | 2,631 | 16 ms |
| `en-US` | General American | 291 kB | 2,330 | 16 ms |
| `fr-FR` | Parisian standard | 65 kB | 1,542 | 4.0 ms |
| `es-ES` | Castilian Spanish | 17 kB | 1,209 | 1.4 ms |
| `it-IT` | Standard Italian (DiPI, modern) | 59 kB | 2,328 | 3.4 ms |
| `pt-BR` | Brazilian Portuguese (São Paulo and Rio news speech) | 28 kB | 645 | 1.8 ms |
| `ko-KR` | Standard Korean (표준 발음법) | 44 kB | 130 | 3.5 ms |

Load is the time of the first `G2P(lang)` in a new process, the median of 25 runs on an AMD Ryzen 9 8945HS.

## Accuracy

Words read wrong per 100 bench words, the best per language in bold. A word is wrong when its phones or its stressed
syllable differ from the gold reading. Some systems mark stress on fewer than a quarter of the words. For them only the
phones are scored: DeepPhonemizer in English, gruut in German, Spanish and Portuguese, epitran in German, Spanish,
Italian and Portuguese, CharsiuG2P in Spanish, Italian and Portuguese, and all systems in French and Korean.
Differences of notation, and a French liaison or schwa that the gold leaves out, are not counted (`judge` in
`benchmark/score.py`).

| | de-DE | en-US | fr-FR | es-ES | it-IT | pt-BR | ko-KR |
|---|---|---|---|---|---|---|---|
| tinyg2p | **2.24** | **1.35** | **1.16** | **0.97** | **1.84** | **1.70** | **0.69** |
| DeepPhonemizer |  | 3.46 |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  | 4.18 |
| g2p_en |  | 5.30 |  |  |  |  |  |
| misaki |  | 3.99 |  |  |  |  | 7.36 |
| g2pK2 (word by word) |  |  |  |  |  |  | 6.91 |
| KoG2P |  |  |  |  |  |  | 8.98 |
| espeak-ng | 14.44 | 6.78 | 4.65 | 1.74 | 6.19 | 16.45 | 13.49 |
| gruut | 25.21 | 6.12 | 4.40 | 1.90 | 26.26 | 21.80 |  |
| CharsiuG2P | 33.43 | 12.79 | 7.02 | 11.00 | 8.61 | 23.89 | 14.30 |
| epitran | 38.72 |  | 32.86 | 10.95 | 25.13 | 75.80 | 19.53 |

The bench has 502 sentences per language. 250 are drawn at random from the Leipzig Corpora Collection (CC BY 4.0): news
in German, French, Spanish, Italian and Brazilian Portuguese, Wikipedia in English. The other 252 are 21 from each of 12
Wikipedia articles of that language (CC BY-SA 4.0): diabetes, photosynthesis, compiler, contract, bread, volcano, jazz,
black hole, vaccine, inflation, operating system, hospital. The Korean bench is 251 sentences of Leipzig news and 251 of
Leipzig Wikipedia. Its gold, like tinyg2p, reads words that stand together without punctuation as one phrase. The other
systems ran with the versions locked in `benchmark/systems/` and with the espeak-ng library of the system. The bench
and its scripts are in [`benchmark/`](https://github.com/lars76/tinyg2p/tree/main/benchmark), where you can also score
your own system.

## Speed

Bench words per second on one thread, model loaded, empty cache, the fastest per language in bold. DeepPhonemizer,
CharsiuG2P, epitran, KoG2P and g2pK2 (word by word) read each word alone, the others one sentence per call. tinyg2p
caches every word it has read and uses all cores on long texts. A call empties the cache first when it holds more than
500,000 words. One call reads the English bench repeated to 20 million words in 1.6 s, most of them cache hits.
Measured on an AMD Ryzen 9 8945HS.

| | de-DE | en-US | fr-FR | es-ES | it-IT | pt-BR | ko-KR |
|---|---|---|---|---|---|---|---|
| tinyg2p | 110k | **178k** | **192k** | 248k | 216k | **205k** | 142k |
| DeepPhonemizer |  | 4k |  |  |  |  |  |
| g2pK2 |  |  |  |  |  |  | 2k |
| g2p_en |  | 11k |  |  |  |  |  |
| misaki |  | 10k |  |  |  |  | 2k |
| g2pK2 (word by word) |  |  |  |  |  |  | 143 |
| KoG2P |  |  |  |  |  |  | 8k |
| espeak-ng | **171k** | 134k | 181k | **444k** | **239k** | 177k | **356k** |
| gruut | 25 | 126 | 154 | 26 | 183 | 169 |  |
| CharsiuG2P | 19 | 24 | 25 | 30 | 25 | 22 | 11 |
| epitran | 26k |  | 33k | 123k | 89k | 59k | 23k |

## License

MIT, see [LICENSE](https://github.com/lars76/tinyg2p/blob/main/LICENSE).

