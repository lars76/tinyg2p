"""Grapheme-to-phoneme reader: G2P reads words and running text into IPA.

The models are in tinyg2p/models. The reading itself is done by the Rust extension tinyg2p._core.
"""

import gzip, os, re
from typing import NamedTuple
from ._core import Core

__all__ = ["G2P", "Word"]


class Word(NamedTuple):
    """One word of a text read by G2P.read. start and end are character offsets into the text.

    ipa and phones are the reading in context: a context rule may give a form that the word does not
    have alone (French les in les amis reads lez, English the in the apple ði).
    """

    start: int
    end: int
    ipa: str
    phones: tuple[str, ...]


_SURROGATE: re.Pattern[str] = re.compile("[\ud800-\udfff]")


class G2P:
    """The reader of one language.

    A G2P pickles as its language, so it can be sent to worker processes. After a fork the child
    gets its own Core on first use, because the word cache of a Core is not shared across processes.
    """

    _lang: str
    _core: Core
    _pid: int

    def __init__(self, lang: str) -> None:
        """Load the shipped model of lang, a BCP 47 tag such as de-DE. A ValueError lists the shipped tags."""
        folder = os.path.join(os.path.dirname(__file__), "models")
        files = {f.removesuffix(".model.json.gz"): f for f in sorted(os.listdir(folder)) if f.endswith(".model.json.gz")}
        if lang not in files:
            raise ValueError(f"unknown language {lang!r}, expected one of {', '.join(files)}")
        with open(os.path.join(folder, files[lang]), "rb") as fh:
            self._core = Core(gzip.decompress(fh.read()))
        self._lang, self._pid = lang, os.getpid()

    def __reduce__(self) -> "tuple[type[G2P], tuple[str]]":
        return type(self), (self._lang,)

    @property
    def _now(self) -> Core:
        if self._pid != os.getpid():
            self._core, self._pid = self._core.fork(), os.getpid()
        return self._core

    def read(self, s: str) -> list[Word]:
        """The words of s with their readings. Lone surrogates, which UTF-8 cannot encode, are read as U+FFFD."""
        try:
            return self._now.read(s, Word)
        except UnicodeEncodeError:
            return self._now.read(_SURROGATE.sub("\ufffd", s), Word)

    def ipa(self, s: str) -> str:
        """s with each word replaced by its IPA reading in context, as in read.

        Lone surrogates are read as U+FFFD and stay as written.
        """
        try:
            return self._now.ipa(s)
        except UnicodeEncodeError:
            out, at = list[str](), 0
            for w in self.read(s):
                out += [s[at:w.start], w.ipa]
                at = w.end
            return "".join(out) + s[at:]
