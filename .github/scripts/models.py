"""Demande un petit modèle à la vraie bibliothèque, pour `e2e-tools-windows.ps1`.

Code 0 si elle le rend. Arguments : `huggingface`, `copies` (Hugging Face sans liens
symboliques) ou `whisper`.
"""

import hashlib
import os
import sys
import urllib.request
import warnings
from importlib.metadata import distribution
from typing import Union

from tqdm import tqdm

kind = sys.argv[1]
if kind == "whisper":
    # Ses propres `_download` et adresses, sans PyTorch que `import whisper` demande.
    source = distribution("openai-whisper").locate_file("whisper/__init__.py").read_text("utf-8")
    url = source.split('"tiny": "')[1].split('"')[0]
    function = source[source.index("def _download") : source.index("def available_models")]
    scope = dict(globals(), urllib=urllib, tqdm=tqdm, Union=Union, warnings=warnings, hashlib=hashlib)
    exec(function, scope)
    root = os.path.join(os.path.expanduser("~"), ".cache", "whisper")
    path = scope["_download"](url, root, False)
    assert os.path.getsize(path) > 70_000_000
else:
    import huggingface_hub
    from huggingface_hub import file_download

    if kind == "copies":
        file_download.are_symlinks_supported = lambda *_, **__: False
    for name, size in (("config.json", 548), ("vocab.txt", 4679)):
        path = huggingface_hub.hf_hub_download("hf-internal-testing/tiny-random-bert", name)
        assert os.path.getsize(path) == size
        assert os.path.islink(path) == (kind != "copies"), path
print("rendu :", path)
