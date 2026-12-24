# /// script
# requires-python = "==3.12.*"
# dependencies = ["transformers==5.24.0", "torch==2.15.0"]
# [tool.uv.sources]
# torch = { index = "pytorch-cpu" }
# [[tool.uv.index]]
# name = "pytorch-cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
# ///
"""CharsiuG2P (byT5 small) from the Hugging Face hub. It reads each distinct word once and gives IPA with tone
letters."""

if __name__ == "__main__":
    import pathlib, sys
    sys.path[0] = str(pathlib.Path(__file__).parents[1])
    import run
    sys.exit(run.serve())

import sys, torch
from transformers import AutoTokenizer, T5ForConditionalGeneration

NAME = "CharsiuG2P"
TAGS = "de-DE", "en-US", "en-GB", "fr-FR", "es-ES", "it-IT", "pt-BR", "ko-KR", "zh-CN", "yue-HK", "ja-JP"
LANGS = {"de-DE": "ger", "en-US": "eng-us", "en-GB": "eng-uk", "fr-FR": "fra", "es-ES": "spa", "it-IT": "ita", "pt-BR": "por-bz", "ko-KR": "kor",
         "zh-CN": "zho-s", "yue-HK": "yue", "ja-JP": "jpn"}
model = T5ForConditionalGeneration.from_pretrained("charsiu/g2p_multilingual_byT5_small_100", revision="ed5cf99707fb39f5f3ccc461530d56b6fb531fd3").eval()
tokenizer = AutoTokenizer.from_pretrained("google/byt5-small", revision="68377bdc18a2ffec8a0533fef03b1c513a4dd49d")


def read_words(words, tag):
    u, out = sorted(set(words), key=len), {}
    with torch.inference_mode():
        for i in range(0, len(u), 64):
            x = tokenizer([f"<{LANGS[tag]}>: {w}" for w in u[i:i + 64]], padding=True, add_special_tokens=False, return_tensors="pt")
            out.update(zip(u[i:i + 64], tokenizer.batch_decode(model.generate(**x, num_beams=1, max_length=50), skip_special_tokens=True)))
            print(f"{NAME} {tag}: {len(out)}/{len(u)} words", file=sys.stderr, flush=True)
    return [out[w] for w in words]
