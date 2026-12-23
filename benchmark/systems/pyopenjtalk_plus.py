# /// script
# requires-python = ">=3.13"
# dependencies = ["pyopenjtalk-plus==0.4.1.post10"]
# ///
"""pyopenjtalk-plus, read as in pyopenjtalk.py. This row is not independent: our ja-JP model is distilled from its
readings, and the bench conventions follow it."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import pyopenjtalk
from run import kana

NAME = "pyopenjtalk-plus"
TAGS = ("ja-JP",)


def read_sentence(text, tag):
    return " ".join(kana([n["pron"].replace("’", "") for n in pyopenjtalk.run_frontend(text)], tag))
