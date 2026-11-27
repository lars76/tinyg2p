# /// script
# requires-python = "==3.12.*"
# dependencies = ["deep-phonemizer==0.0.19", "torch==2.15.0"]
# [tool.uv.sources]
# torch = { index = "pytorch-cpu" }
# [[tool.uv.index]]
# name = "pytorch-cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
# ///
"""DeepPhonemizer with the English checkpoint en_us_cmudict_ipa, downloaded next to this file on first use."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import hashlib, sys, urllib.request
from pathlib import Path
import torch
from dp.preprocessing.text import Preprocessor, LanguageTokenizer, SequenceTokenizer

NAME = "DeepPhonemizer"
TAGS = ("en-US",)
CHECKPOINT = Path(__file__).with_name("en_us_cmudict_ipa.pt")
if not CHECKPOINT.exists():
    urllib.request.urlretrieve("https://huggingface.co/mrfakename/deep-phonemizer/resolve/e0aba0873471d8a810186b7d41aff0b1d90111a0/en_us_cmudict_ipa.pt", CHECKPOINT)
if hashlib.sha256(CHECKPOINT.read_bytes()).hexdigest() != "cadce3d77597b55e772799cb46994ab29a460f1a62a87207b52f3cdb29894e02":
    sys.exit(f"{CHECKPOINT}: checksum mismatch")
torch.serialization.add_safe_globals([Preprocessor, LanguageTokenizer, SequenceTokenizer, set])
load = torch.load
torch.load = lambda *a, **k: load(*a, **{**k, "weights_only": True})
from dp.phonemizer import Phonemizer

phonemizer = Phonemizer.from_checkpoint(str(CHECKPOINT), device="cpu")


def read_words(words, tag):
    return phonemizer.phonemise_list(words, lang="en_us", batch_size=64).phonemes
