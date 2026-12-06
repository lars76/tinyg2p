# /// script
# requires-python = "==3.12.*"
# dependencies = ["g2pk2==0.0.3", "python-mecab-ko==1.3.7", "nltk==3.10.4"]
# ///
"""g2pK2 with the MeCab dictionary of python-mecab-ko. It reads a whole sentence, applies its rules also across words,
and gives a Hangul pronunciation spelling (학꾜), written as IPA by run.hangul. It needs the NLTK data cmudict for
English words."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

from g2pk2 import G2p
from run import hangul

NAME = "g2pK2"
TAGS = ("ko-KR",)
g2p = G2p()


def read_sentence(text, tag):
    return hangul(g2p(text))
