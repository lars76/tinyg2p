# Changelog

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed
- French: 1, 21, 31 ... before a feminine noun (1 heure: une heure, 21 personnes: vingt et une personnes).
- Two numbers side by side (from 1,000 200 came) are read as two.
- One cent, penny or centavo is singular ($1.01).

### Changed
- JavaScript: a `k` that is no number is a TypeError.
- Python: other threads run while a model loads.
- Rust: `Reader` is now `G2P`, made with `load(tag)` or `from_bytes(bytes)`, as in npm. A `Word` has `ipa()`,
  `phones()` and `p` itself, and its alternatives are words too. `Reading` is gone.
- Rust: `foreign` gives one tag, and `read_foreign` takes only the other model.
- A model file names one model for its foreign words. Model files of 0.3 for Mandarin, Cantonese, Japanese and Korean do
  not load, nor do the new ones in 0.3.

## [0.3.1] - 2026-12-29

### Changed
- French c'est links before a vowel (c'est important).
- Japanese 良い is read ii, and & between two words アンド.
- Birth-year generations in Mandarin and Cantonese are read digit by digit (80后, 90後).

### Fixed
- Fewer wrong readings of words with several readings in most languages (nach Spielende, eu almoço, English there).
- Japanese numbers in kanji with a counter (九十分, 何百人).
- Korean tense sounds after verb stems (머리를 감기) and links across a closing quote.
- British vowels and stress (peanut, expertise, massage).
- Numbers and abbreviations (2016/17, 23h30, 2a edizione, 3∶1).

## [0.3.0] - 2026-12-26

Many readings change.

### Added
- British English (`en-GB`), Mandarin (`zh-CN`), Cantonese (`yue-HK`) and Japanese (`ja-JP`).
- Numbers are read as words: amounts, dates, times, money, units and phone numbers.
- Roman numerals in the European languages (Louis XIV, World War II).
- Words with several readings are read by their context (I read it, to read).
- & is read in English and German (Salt & Pepper, R&D), and in Japanese in names of capitals.

### Changed
- New models for all languages. The README has the accuracy.
- `p` is how likely a reading is right. In 0.2.0 it was too low for common words.
- Names and foreign words are read better, and each part of a hyphen word is read as a word of
  its own (Covid-dix-neuf).
- Function words are unstressed, as in speech (German können and gegen, Italian una and non).
- Brazilian Portuguese links words as in speech: os amigos with z, mar aberto with ɾ.
- Latin words in Korean text that have no Korean reading of their own are read as English.
- Common abbreviations are read as words.
- `ipa` drops the dot of an abbreviation inside a sentence (Dr. Müller).

### Fixed
- Initials with dots (F.B.I., J.R.R.) are read like FBI and JRR.

## [0.2.0] - 2026-12-09

Three new languages, a probability and alternative readings for every word, and packages
for JavaScript and Rust.

### Added
- Italian (`it-IT`), Brazilian Portuguese (`pt-BR`) and Korean (`ko-KR`). On the
  [benchmark](https://github.com/lars76/tinyg2p/tree/main/benchmark) they read 1.84, 1.70
  and 0.69 of 100 words wrong.
- `read(s, k)` gives each word up to `k - 1` alternative readings with their probabilities.
- An npm package for browsers and Node, and a Rust crate, both with the same API.
- A [browser demo](https://lars76.github.io/tinyg2p/).

### Changed
- `Word` has two new fields, `p` and `alternatives`.
- New models for German, English, French and Spanish, mostly better loanwords and foreign
  names, for example German Design `diˈzaɪn` and English Wrocław `ˈvɹɔtswɑf`.
- `ipa` is up to 30 % faster on new words. `read` is up to 34 % slower in German, because
  it now computes `p`.

### Fixed
- `ipa` and `read` no longer crash on `<` followed by a very long word.

## [0.1.0] - 2026-11-29

First release: German, English, French and Spanish.

[Unreleased]: https://github.com/lars76/tinyg2p/compare/v0.3.1...HEAD
[0.3.1]: https://github.com/lars76/tinyg2p/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/lars76/tinyg2p/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/lars76/tinyg2p/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/lars76/tinyg2p/releases/tag/v0.1.0
