# /// script
# requires-python = ">=3.13"
# dependencies = ["pycantonese==5.0.0"]
# ///
"""PyCantonese: characters_to_jyutping, one token per word, written as IPA by run.syllables. A word without a reading is
kept."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import pycantonese
from run import syllables

NAME = "PyCantonese"
TAGS = ("yue-HK",)


def read_sentence(text, tag):
    return " ".join(syllables(j, tag) if j else w for w, j in pycantonese.characters_to_jyutping(text))
