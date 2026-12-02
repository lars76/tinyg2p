# /// script
# requires-python = "==3.11.*"
# dependencies = ["gruut[de,fr,es,it,pt]==2.4.0"]
# ///
"""gruut with the language packs for German, French, Spanish, Italian and Portuguese."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import gruut

NAME = "gruut"
TAGS = "de-DE", "en-US", "fr-FR", "es-ES", "it-IT", "pt-BR"


def read_sentence(text, tag):
    out = " ".join("".join(w.phonemes) for s in gruut.sentences(text, lang=tag.lower()) for w in s if w.is_spoken and w.phonemes)
    for a, b in [("aeː", "aɪ"), ("aoː", "aʊ"), ("ɔøː", "ɔʏ")] if tag == "de-DE" else []:
        out = out.replace(a, b)
    return out
