# Changelog

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

British English, new models for all languages, and readings of function words, abbreviations
and units as in speech.

### Added
- British English (`en-GB`), with a model of its own (Standard Southern British, non-rhotic).
  On the benchmark it reads 1.45 of 100 words wrong.

### Changed
- New models for all languages. Words read wrong per 100 benchmark words: de-DE 2.07, en-US
  1.47, fr-FR 1.05, es-ES 0.76, it-IT 1.39, pt-BR 1.44, ko-KR 0.43. The benchmark gold now
  follows the conventions below, so these do not compare with 0.2.0.
- Function words are unstressed as in speech: German finite forms of haben, sein, werden and
  the modal verbs and simple prepositions, English weak you and do (jə, də), Italian una, uno
  and non as articles, Spanish santo and santa before a name, Brazilian Portuguese por and
  porque (poʁ, poʁˈke). A stressed use stays stressed (Er ruft an. eːɐ ˈʁuːft ˈan, uno dei).
- English noun/verb homographs after a determiner are the noun (an increase ˈɪnkɹiːs).
- French keeps the mute e after a consonant and a liquid before a consonant (notre père
  nɔtʁə pɛʁ), and est links before un and une (il est un ami).
- Korean compounds that no dictionary lists are read from their parts (화물연대, 구속영장).
- Unit symbols and abbreviations read as words (km, kg, Dr., dott.).
- `ipa` is about 1% slower.

### Fixed
- Initials with dots that are not in the word list (F.B.I., J.R.R.) are read like FBI and JRR.
  Before, they stayed as written.
- `ipa` drops the dot of an abbreviation inside a sentence (Dr. Müller), so a speech engine
  does not end the sentence there. `read` counts that dot in the word.
- An English 's written apart (Lockheed 's) takes the form of the ending (z, s or ɪz).
- French keeps the mute e before an enclitic after two consonants (semble-t-il sɑ̃blətil).
- A word without a vowel letter is spelled (Italian Pd pidˈdi), and so is a lower-case
  consonant before capitals (mRNA).
- German Laut, Werden and Mithilfe at the start of a sentence are the preposition and the
  auxiliary (Laut Polizei laʊt poliˈtsaɪ, Werden Sie), not the noun.

## [0.2.0] - 2026-12-09

Three new languages, a probability and alternative readings for every word, and packages
for JavaScript and Rust. Python code only breaks if it uses `Word` as a 4-tuple.

### Added
- Italian (`it-IT`), Brazilian Portuguese (`pt-BR`) and Korean (`ko-KR`). On the
  [benchmark](https://github.com/lars76/tinyg2p/tree/main/benchmark) they read 1.84, 1.70
  and 0.69 of 100 words wrong.
- `read(s, k)` gives each word up to `k - 1` alternative readings, for `k` from 1 to 100.
  `Word.p` is the probability of the reading, and `Word.alternatives` holds the others,
  each with its own `p`. In "I read it.", `read` gives `ˈɹiːd` with p 0.89 and the
  alternative `ˈɹɛd`.
- An npm package for browsers and Node, and a Rust crate, both with the same API.
- A [browser demo](https://lars76.github.io/tinyg2p/).

### Changed
- `Word` has two new fields, `p` and `alternatives`, so it is a 6-tuple. Code that
  unpacks a word into four names (`start, end, ipa, phones = w`), compares it with a
  4-tuple or counts on `len(w) == 4` must use the field names or `w[:4]`.
- New models for German, English, French and Spanish, mostly better loanwords and foreign
  names, for example German Design `diˈzaɪn` and English Wrocław `ˈvɹɔtswɑf`.
- `ipa` is up to 30 % faster on new words. `read` is up to 34 % slower in German, because
  it now computes `p`.

### Fixed
- `ipa` and `read` no longer crash on `<` followed by a very long word.

## [0.1.0] - 2026-11-29

First release: German, English, French and Spanish.

[Unreleased]: https://github.com/lars76/tinyg2p/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/lars76/tinyg2p/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/lars76/tinyg2p/releases/tag/v0.1.0
