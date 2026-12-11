# /// script
# requires-python = ">=3.13"
# dependencies = []
# ///
"""espeak-ng through the system library libespeak-ng. Korean is read as phoneme mnemonics, since the IPA of espeak-ng
drops the tense mark of ㅉ (tS;-), and written as IPA by KO. Its tense mark - is ͈ before a vowel or glide and is dropped
elsewhere (an unreleased coda is not tense). en-GB is the voice en-gb-x-rp (Received Pronunciation). The voice that
espeak-ng -v en-gb selects (file gmw/en) reads BATH with a short a, and the library does not find it by the name en-gb."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import ctypes, ctypes.util, re

NAME = "espeak-ng"
TAGS = "de-DE", "en-US", "en-GB", "fr-FR", "es-ES", "it-IT", "pt-BR", "ko-KR"
VOICES = {"de-DE": b"de", "en-US": b"en-us", "en-GB": b"en-gb-x-rp", "fr-FR": b"fr", "es-ES": b"es", "it-IT": b"it", "pt-BR": b"pt-br", "ko-KR": b"ko"}
lib = ctypes.CDLL(ctypes.util.find_library("espeak-ng"))
lib.espeak_Initialize(0x02, 0, None, 0)
lib.espeak_TextToPhonemes.restype = ctypes.c_char_p
lib.espeak_TextToPhonemes.argtypes = [ctypes.POINTER(ctypes.c_char_p), ctypes.c_int, ctypes.c_int]
KO = [("u-", "ɯ"), ("tS;?-", "t͈ɕ"), ("tS;?", "tɕ"), ("dZ;?", "dʑ"), ("-(?=[',]?[aeiouɯE@jw])", "͈"), ("[-;!]", "")]
KO_LETTERS = str.maketrans({"N": "ŋ", "*": "ɾ", "L": "l", "R": "ɾ", "@": "ʌ", "E": "ɛ", "'": "ˈ", ",": "ˌ", ":": "ː"})
voice = None


def read_sentence(text, tag):
    global voice
    if voice != tag:
        assert lib.espeak_SetVoiceByName(VOICES[tag]) == 0
        voice = tag
    buf = ctypes.c_char_p(text.encode())
    p, out = ctypes.pointer(buf), []
    while buf.value and (r := lib.espeak_TextToPhonemes(p, 1, 0 if tag == "ko-KR" else 0x02)) is not None:
        out.append(r.decode())
    out = " ".join(out)
    if tag == "ko-KR":
        for a, b in KO:
            out = re.sub(a, b, out)
        out = out.translate(KO_LETTERS)
    return out
