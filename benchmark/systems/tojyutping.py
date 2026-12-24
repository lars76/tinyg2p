# /// script
# requires-python = ">=3.13"
# dependencies = ["ToJyutping==3.2.0"]
# ///
"""ToJyutping: one Jyutping syllable per character, written as IPA by run.syllables. A character without a reading is
kept."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import ToJyutping
from run import syllables

NAME = "ToJyutping"
TAGS = ("yue-HK",)


def read_sentence(text, tag):
    return " ".join(syllables(j, tag) if j else c for c, j in ToJyutping.get_jyutping_list(text))
