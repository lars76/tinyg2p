# /// script
# requires-python = ">=3.13"
# dependencies = ["pypinyin==0.55.0"]
# ///
"""pypinyin: lazy_pinyin with its default phrases, one numbered syllable per character, without tone sandhi, written as
IPA by run.syllables."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

from pypinyin import Style, lazy_pinyin
from run import syllables

NAME = "pypinyin"
TAGS = ("zh-CN",)


def read_sentence(text, tag):
    return " ".join(syllables(p, tag) for p in lazy_pinyin(text, style=Style.TONE3, neutral_tone_with_five=True))
