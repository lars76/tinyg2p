# /// script
# requires-python = "==3.12.*"
# dependencies = ["epitran==1.35.3"]
# ///
"""epitran. English needs flite and is not run."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import functools, epitran

NAME = "epitran"
TAGS = "de-DE", "fr-FR", "es-ES", "it-IT", "pt-BR", "ko-KR"
reader = functools.cache(lambda tag: epitran.Epitran({"de-DE": "deu-Latn", "fr-FR": "fra-Latn", "es-ES": "spa-Latn", "it-IT": "ita-Latn", "pt-BR": "por-Latn", "ko-KR": "kor-Hang"}[tag]))


def read_words(words, tag):
    return [reader(tag).transliterate(w) for w in words]
