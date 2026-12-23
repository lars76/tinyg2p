# /// script
# requires-python = "==3.13.*"
# dependencies = ["g2pw==0.1.2", "onnxruntime==1.32.0", "transformers==5.24.0", "torch==2.15.0"]
# [tool.uv.sources]
# torch = { index = "pytorch-cpu" }
# [[tool.uv.index]]
# name = "pytorch-cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
# ///
"""g2pW with its v2 ONNX model (about 600 MB, downloaded once into ~/.cache/g2pw): numbered pinyin per character,
without tone sandhi, written as IPA by run.syllables. A character without a reading is kept."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

from pathlib import Path
from g2pw import G2PWConverter
from run import syllables

NAME = "g2pW"
TAGS = ("zh-CN",)
(Path.home() / ".cache/g2pw").mkdir(parents=True, exist_ok=True)
conv = G2PWConverter(model_dir=str(Path.home() / ".cache/g2pw/G2PWModel"), style="pinyin", enable_non_tradional_chinese=True, num_workers=0)


def read_sentence(text, tag):
    return " ".join(syllables(p, tag) if p else c for c, p in zip(text, conv([text])[0]))
