# /// script
# requires-python = "==3.12.*"
# dependencies = ["misaki[en,ko]==0.9.4", "python-mecab-ko==1.3.7", "torch==2.15.0"]
# [tool.uv.sources]
# torch = { index = "pytorch-cpu" }
# [[tool.uv.index]]
# name = "pytorch-cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
# ///
"""misaki, with espeak-ng for unknown English words through the system library libespeak-ng. Korean comes out as a
Hangul pronunciation spelling (학꾜) and is written as IPA by run.hangul. It needs the NLTK data
cmudict."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import ctypes.util, espeakng_loader

espeakng_loader.get_library_path = lambda: ctypes.util.find_library("espeak-ng")
espeakng_loader.get_data_path = lambda: "/usr/share/espeak-ng-data"
from misaki import en, espeak, ko
from run import hangul

NAME = "misaki"
TAGS = "en-US", "ko-KR"
LETTERS = str.maketrans({"A": "eɪ", "I": "aɪ", "O": "oʊ", "W": "aʊ", "Y": "ɔɪ", "Q": "əʊ", "T": "ɾ", "ᵊ": "ə", "ʤ": "dʒ", "ʧ": "tʃ"})
g2p = en.G2P(trf=False, british=False, fallback=espeak.EspeakFallback(british=False))
g2p_ko = ko.KOG2P()


def read_sentence(text, tag):
    if tag == "ko-KR":
        return hangul(g2p_ko(text)[0])
    return g2p(text)[0].translate(LETTERS)
