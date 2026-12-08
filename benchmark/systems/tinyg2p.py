# /// script
# requires-python = ">=3.13"
# dependencies = ["tinyg2p"]
# [tool.uv.sources]
# tinyg2p = { path = "../.." }
# ///
"""tinyg2p from this repository."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import functools, run
from tinyg2p import G2P

NAME = "tinyg2p"
TAGS = run.TAGS
reader = functools.cache(G2P)


def read_sentence(text, tag):
    return reader(tag).ipa(text)

