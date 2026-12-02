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

G2P("de-DE").read("Das Krankenhaus ist groß.")
# [Word(start=0, end=3, ipa='das', phones=('d', 'a', 's')),
#  Word(start=4, end=15, ipa='ˈkʁaŋkənhaʊs', phones=('ˈ', 'k', 'ʁ', ...)), ...]
```

`ipa` returns the text with each word replaced by its phones. `ˈ` marks the stressed syllable. Numbers, punctuation
and words that cannot be read stay as written. French output has no `ˈ`: French stress falls on the last vowel of a
phrase, not of a word.

`read` returns one `Word` per word read. It holds the character offsets in the text (`start`, `end`) and the phones as a
tuple (`phones`), one item per sound. `ˈ` is an item of its own. A German or English diphthong is one item (`aɪ`). A
Spanish, Italian or Portuguese diphthong is a vowel and a glide (`a`, `j`). `tʃ` and `dʒ` are one item, and so is `ts`
in German and Italian. In French each is two items (`t`, `ʃ`). An Italian long consonant is two items (`t` `t` in fatto,
`t` `ts` in pizza), and the open vowels `ɛ` and `ɔ` occur only in stressed syllables and in spelled letter names. In
Brazilian Portuguese, t and d before i are `tʃ` and `dʒ`. Some consonant clusters get the short i that speakers insert
(advogado `adʒivoˈɡadu`, pneu `piˈnew`, ritmo `ˈʁitʃimu`), others do not (pacto `ˈpaktu`, técnico `ˈtɛkniku`). A nasal
diphthong is a nasal vowel and a glide (`ɐ̃`, `w`), and coda r is `ʁ`, coda l `w` and coda s `s`.

## Languages

| Tag | Variety | Model | Exception words | Load |
|---|---|---|---|---|
| `de-DE` | Standard German | 277 kB | 2,631 | 21 ms |
| `en-US` | General American | 291 kB | 2,330 | 21 ms |
| `fr-FR` | Parisian standard | 65 kB | 1,542 | 5 ms |
| `es-ES` | Castilian Spanish | 17 kB | 1,209 | 1.5 ms |
| `it-IT` | Standard Italian (DiPI, modern) | 59 kB | 2,328 | 3.9 ms |
| `pt-BR` | Brazilian Portuguese (São Paulo and Rio news speech) | 28 kB | 645 | 1.8 ms |

Load is the time of the first `G2P(lang)` in a new process, the median of 25 runs on an AMD Ryzen 9 8945HS.

## Accuracy

Words read wrong per 100 bench words, the best per language in bold. A word is wrong when its phones or its stressed
syllable differ from the gold reading. Some systems mark stress on fewer than a quarter of the words. For them only the
phones are scored: DeepPhonemizer in English, gruut in German, Spanish and Portuguese, epitran in German, Spanish,
Italian and Portuguese, CharsiuG2P in Spanish, Italian and Portuguese, and all systems in French. In French, a final z,
t, n, p or ə that the gold lacks is not counted. It is a liaison or a schwa that the gold leaves out. In Italian, an
open ɛ or ɔ outside the stressed syllable and a short ʎ, ɲ, ʃ, ts or dz between vowels are not counted. In Portuguese,
the r, l and s at the end of a syllable, the diphthong before r (-eiro) and the spelling of nasal vowels are compared in
one notation.

| | de-DE | en-US | fr-FR | es-ES | it-IT | pt-BR |
|---|---|---|---|---|---|---|
| tinyg2p | **2.24** | **1.35** | **1.16** | **0.97** | **1.84** | **1.70** |
| DeepPhonemizer |  | 3.46 |  |  |  |  |
| misaki |  | 3.99 |  |  |  |  |
| g2p_en |  | 5.30 |  |  |  |  |
| espeak-ng | 14.39 | 6.78 | 4.60 | 1.74 | 6.19 | 16.45 |
| gruut | 25.21 | 6.12 | 4.40 | 1.90 | 26.26 | 21.80 |
| CharsiuG2P | 33.43 | 12.79 | 7.02 | 11.00 | 8.61 | 23.89 |
| epitran | 38.72 |  | 32.86 | 10.95 | 25.13 | 75.80 |

The bench has 502 sentences per language. 250 are drawn at random from the Leipzig Corpora Collection (CC BY 4.0): news
in German, French, Spanish, Italian and Brazilian Portuguese, Wikipedia in English. The other 252 are 21 from each of 12
Wikipedia articles of that language (CC BY-SA 4.0): diabetes, photosynthesis, compiler, contract, bread, volcano, jazz,
black hole, vaccine, inflation, operating system, hospital. The other systems ran with the versions locked in
`benchmark/systems/` and with the espeak-ng library of the system. The bench and its scripts are in
[`benchmark/`](https://github.com/lars76/tinyg2p/tree/main/benchmark), where you can also score your own system.

## Speed

Bench words per second on one thread, model loaded, empty cache, the fastest per language in bold. DeepPhonemizer,
CharsiuG2P and epitran read each word alone, the others one sentence per call. tinyg2p caches every word it has read and
uses all cores on long texts. A call empties the cache first when it holds more than 500,000 words. One call reads the
English bench repeated to 20 million words in 1.6 s, most of them cache hits. Measured on an AMD Ryzen 9 8945HS.

| | de-DE | en-US | fr-FR | es-ES | it-IT | pt-BR |
|---|---|---|---|---|---|---|
| tinyg2p | 110k | **178k** | **192k** | 248k | 216k | **205k** |
| DeepPhonemizer |  | 4k |  |  |  |  |
| misaki |  | 10k |  |  |  |  |
| g2p_en |  | 11k |  |  |  |  |
| espeak-ng | **171k** | 134k | 181k | **444k** | **239k** | 177k |
| gruut | 25 | 126 | 154 | 26 | 183 | 169 |
| CharsiuG2P | 19 | 24 | 25 | 30 | 25 | 22 |
| epitran | 26k |  | 33k | 123k | 89k | 59k |

## License

MIT, see [LICENSE](https://github.com/lars76/tinyg2p/blob/main/LICENSE).

