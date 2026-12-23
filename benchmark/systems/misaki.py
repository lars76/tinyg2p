# /// script
# requires-python = "==3.12.*"
# dependencies = ["misaki[en,ko,zh]==0.9.4", "python-mecab-ko==1.3.7", "torch==2.15.0"]
# [tool.uv.sources]
# torch = { index = "pytorch-cpu" }
# [[tool.uv.index]]
# name = "pytorch-cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
# ///
"""misaki, with espeak-ng (system library) for unknown English words. Korean comes as a Hangul spelling (run.hangul) and
needs the NLTK data cmudict. The en-GB row is not independent: gb_gold.json of misaki is a source of our lexicon and of
the bench gold. zh-CN is the default ZHG2P without tone sandhi. Its IPA has no syllable boundary (i→nɥe↘ is yin yue or
yi nüe), so word replaces ZHG2P.word2ipa and writes the pinyin with the table of our model."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import ctypes.util, espeakng_loader

espeakng_loader.get_library_path = lambda: ctypes.util.find_library("espeak-ng")
espeakng_loader.get_data_path = lambda: "/usr/share/espeak-ng-data"
from misaki import en, espeak, ko, zh
from pypinyin import Style, lazy_pinyin
from run import hangul, syllables

NAME = "misaki"
TAGS = "en-US", "en-GB", "ko-KR", "zh-CN"


def word(w):
    """The IPA of a jieba word: the lazy_pinyin call of ZHG2P.word2ipa through the table of our model."""
    return syllables(" ".join(lazy_pinyin(w, style=Style.TONE3, neutral_tone_with_five=True)), "zh-CN")


zh.ZHG2P.word2ipa = staticmethod(word)
g2p_zh = zh.ZHG2P()
LETTERS = str.maketrans({"A": "eɪ", "I": "aɪ", "O": "oʊ", "W": "aʊ", "Y": "ɔɪ", "Q": "əʊ", "T": "ɾ", "ᵊ": "ə", "ʤ": "dʒ", "ʧ": "tʃ"})
g2p = {t: en.G2P(trf=False, british=t == "en-GB", fallback=espeak.EspeakFallback(british=t == "en-GB")) for t in ("en-US", "en-GB")}
g2p_ko = ko.KOG2P()


def read_sentence(text, tag):
    if tag == "ko-KR":
        return hangul(g2p_ko(text)[0])
    if tag == "zh-CN":
        return g2p_zh(text)[0]
    return g2p[tag](text)[0].translate(LETTERS)
