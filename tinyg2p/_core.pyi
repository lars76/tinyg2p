"""Type stub of the reader extension tinyg2p._core, built from src/lib.rs."""

from typing import final

__all__ = ["Core"]

@final
class Core:
    """A loaded model that reads words and running text.

    A Core is not shared across fork(). G2P calls fork() in a child process to get a
    copy with its own word cache.
    """

    def __new__(cls, model: bytes) -> Core:
        """Parse the UTF-8 JSON text of a model file. Raises ValueError on a malformed model."""
    def fork(self) -> Core:
        """A Core on the same model with an empty word cache, for use after os.fork()."""
    def read[T: tuple[int, int, str, tuple[str, ...]]](self, s: str, cls: type[T]) -> list[T]:
        """One cls(start, end, ipa, phones) per word of s that the reader reads. start and end count characters.

        ipa and phones are the reading in context, so they may be a form the context rules give (French les amis: lez).
        """
    def ipa(self, s: str) -> str:
        """s with every word replaced by its IPA reading in context and everything else kept."""
