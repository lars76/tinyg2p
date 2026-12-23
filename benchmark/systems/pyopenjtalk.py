# /// script
# requires-python = ">=3.13"
# dependencies = ["pyopenjtalk==0.4.1"]
# ///
"""pyopenjtalk with NAIST-jdic, downloaded on first use. run_frontend gives a katakana reading per word, which
pyopenjtalk.g2p does not. run.kana writes the words of a sentence as one run, so ッ and ー take their neighbours."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import pyopenjtalk
from run import kana

NAME = "pyopenjtalk"
TAGS = ("ja-JP",)


def read_sentence(text, tag):
    return " ".join(kana([n["pron"].replace("’", "") for n in pyopenjtalk.run_frontend(text)], tag))
