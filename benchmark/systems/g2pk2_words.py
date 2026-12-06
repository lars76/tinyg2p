# /// script
# requires-python = "==3.12.*"
# dependencies = ["g2pk2==0.0.3", "python-mecab-ko==1.3.7", "nltk==3.10.4"]
# ///
"""g2pK2 as in g2pk2.py, but each word read alone, so that none of its rules applies across words."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

from run import load

NAME = "g2pK2 (word by word)"
TAGS = ("ko-KR",)
g2pk2 = load("g2pk2")


def read_words(words, tag):
    return [g2pk2.read_sentence(w, tag) for w in words]
