# Changelog

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

Four new languages, numbers read as words, and readings chosen by the context. Python code only breaks if it builds a
`Word` itself. Model files of 0.2.0 do not load. Many readings change.

### Added
- British English (`en-GB`), Mandarin (`zh-CN`), Cantonese (`yue-HK`) and Japanese (`ja-JP`).
- Numbers are read as words in all languages: amounts, dates, times, money, units, phone
  numbers. Version 0.2.0 left digits as written. English reads 2½ too, 1/2 still stays as
  written. `read` gives a `Word` for each number, and its `phones` can hold a space.
- Roman numerals in the European languages (Louis XIV, World War II).
- Words with several readings are read by their context (I read it, to read. die Band,
  das Band).
- In Rust, `Reader::foreign` and `Reader::read_foreign` give a model of your own the models of its foreign words.
- & between two words is read in English and German (Salt & Pepper), and
  in names of capitals (R&D).

### Changed
- `p` is how likely a reading is right. In 0.2.0 it was too low for common words.
- New models for all languages. The README has the accuracy.
- Names and foreign words are read better, and each part of a hyphen word is read as a word of
  its own (Covid-dix-neuf).
- Function words are unstressed, as in speech (German können and gegen, Italian una and non).
- Brazilian s is z before a vowel or a voiced consonant of the next word (os amigos).
- Unit symbols and common abbreviations are read as words (km, kg).
- `ipa` drops the dot of an abbreviation inside a sentence (Dr. Müller).
- The model files are now `<tag>.model.gz` in a new format. Files of 0.2.0 do not load.
- In Python, `Word` has no defaults for `p` and `alternatives`.
- The models take 4.7 MB (was 0.8 MB), so the packages grow: a wheel is about 6 MB, the npm package 5.4 MB.

### Fixed
- Decomposed Unicode (A and U+0308 for Ä) reads like the composed form in capitals too (TRÄUME).
- Initials with dots (F.B.I., J.R.R.) are read like FBI and JRR.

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
