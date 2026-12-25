# /// script
# requires-python = ">=3.13"
# dependencies = []
# ///
"""espeak-ng through the system library libespeak-ng. Korean, Mandarin and Cantonese are read as phoneme mnemonics,
since the IPA of espeak-ng drops the tense mark of ㅉ and writes 55 and 51 as one tone. KO, mandarin and cantonese write
them as IPA. en-GB is the voice en-gb-x-rp, since the library does not find the voice en-gb by its name."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import ctypes, ctypes.util, re
from run import syllables

NAME = "espeak-ng"
TAGS = "de-DE", "en-US", "en-GB", "fr-FR", "es-ES", "it-IT", "pt-BR", "ko-KR", "zh-CN", "yue-HK"
VOICES = {"de-DE": b"de", "en-US": b"en-us", "en-GB": b"en-gb-x-rp", "fr-FR": b"fr", "es-ES": b"es", "it-IT": b"it", "pt-BR": b"pt-br", "ko-KR": b"ko",
          "zh-CN": b"cmn", "yue-HK": b"yue"}
CMN = [("^w(?=u)", ""), ("y@(?=[nN]?$)", "y"), ("^([pmf]h?)o$", r"\1wo"), ("tS;h", "tɕʰ"), ("tS;", "tɕ"), ("S;", "ɕ"), ("ts\\.h", "ʈʂʰ"), ("ts\\.", "ʈʂ"), ("s\\.", "ʂ"), ("z\\.", "ʐ"), ("i[.\\[]", "ɨ"),
       ("([ptk]|ts)h", r"\1ʰ"), ("@r", "ə˞"), ("o-", "ɤ"), ("X", "x"), ("N|ng", "ŋ"), ("A", "a"), ("@", "ə"), ("[E&]", "ɛ")]
CMN_TONES = {"55": "˥", "35": "˧˥", "214": "˨˩˦", "21": "˨˩˦", "51": "˥˩"}
CMN_SYLLABLE = re.compile("([^0-9]+?)([0-9]+)([nN](?![aeiouyAE@&])|)")
YUE_SYLLABLE = re.compile("([a-z]+?)([1-9])(ng(?![aeiouyw])|[ptkm](?![aeiouyw])|n(?![aeiouywg])|)")
lib = ctypes.CDLL(ctypes.util.find_library("espeak-ng"))
lib.espeak_Initialize(0x02, 0, None, 0)
lib.espeak_TextToPhonemes.restype = ctypes.c_char_p
lib.espeak_TextToPhonemes.argtypes = [ctypes.POINTER(ctypes.c_char_p), ctypes.c_int, ctypes.c_int]
KO = [("u-", "ɯ"), ("tS;?-", "t͈ɕ"), ("tS;?", "tɕ"), ("dZ;?", "dʑ"), ("-(?=[',]?[aeiouɯE@jw])", "͈"), ("[-;!]", "")]
KO_LETTERS = str.maketrans({"N": "ŋ", "*": "ɾ", "L": "l", "R": "ɾ", "@": "ʌ", "E": "ɛ", "'": "ˈ", ",": "ˌ", ":": "ː"})
voice = None


def mandarin(w):
    """IPA of one word of cmn mnemonics (S;'yE35, m@44n). 55 35 214 21 51 are the four tones, any other number is the
    neutral tone and gets no letter. The tone stands before a coda n or N."""
    w = re.sub("[',_|]", "", w)
    out = []
    for onset, tone, coda in CMN_SYLLABLE.findall(w):
        s = onset + coda
        for a, b in CMN:
            s = re.sub(a, b, s)
        out.append(s + CMN_TONES.get(tone, ""))
    return "".join(out) or w


def cantonese(w):
    """IPA of one word of yue mnemonics: Jyutping with the tone before the coda (b'a1t, N'o5), N for ng and the tones 7
    8 9 for 1 3 6."""
    w = re.sub("[',_|]", "", w).replace("N", "ng").translate(str.maketrans("789", "136"))
    return syllables(" ".join(a + c + t for a, t, c in YUE_SYLLABLE.findall(w)), "yue-HK") or w


def read_sentence(text, tag):
    global voice
    if voice != tag:
        assert lib.espeak_SetVoiceByName(VOICES[tag]) == 0
        voice = tag
    buf = ctypes.c_char_p(text.encode())
    p, out = ctypes.pointer(buf), []
    while buf.value and (r := lib.espeak_TextToPhonemes(p, 1, 0 if tag in ("ko-KR", "zh-CN", "yue-HK") else 0x02)) is not None:
        out.append(r.decode())
    out = " ".join(out)
    if tag == "zh-CN":
        return " ".join(mandarin(w) for w in out.split())
    if tag == "yue-HK":
        return " ".join(cantonese(w) for w in out.split())
    if tag == "ko-KR":
        for a, b in KO:
            out = re.sub(a, b, out)
        out = out.translate(KO_LETTERS)
    if tag == "pt-BR":
        # The voice writes the release of ɾ before a consonant as a vowel (porta pˈɔɾətæ).
        out = out.replace("ɾə", "ɾ")
    return out
