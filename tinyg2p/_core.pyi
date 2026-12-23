"""Type stub of the reader extension tinyg2p._core, built from src/python.rs."""

from typing import final

__all__ = ["Core", "MAX_K"]

MAX_K: int
"""The largest k of Core.read and G2P.read. Both raise ValueError above it."""

@final
class Core:
    """A loaded model that reads words and running text."""

    def __new__(cls, model: bytes) -> Core:
        """Parse a model file after gunzip: UTF-8 JSON text, followed by a NUL and binary sections.
        Raises ValueError on a malformed model."""
    def fork(self) -> Core:
        """A Core on the same model with an empty word cache, for use after os.fork()."""
    def read[T: tuple[int, int, str, tuple[str, ...], float, tuple[object, ...]]](
        self, s: str, cls: type[T], k: int = 1
    ) -> list[T]:
        """G2P.read with cls in place of Word."""
    def ipa(self, s: str) -> str:
        """s with each word and number replaced by its IPA reading in context."""
