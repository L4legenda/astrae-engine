"""Repack zhojyu/nedo checkpoints/2026-12-05.pt using only the standard library."""
from hashlib import sha256
from pathlib import Path
import sys
from zipfile import ZipFile

checkpoint = Path(sys.argv[1])
if sha256(checkpoint.read_bytes()).hexdigest() != "2be06733c735120e89ad008b1a79e216290a3026db9b83d5cb6389e06b3c498f":
    raise ValueError("expected the original NeDO 2026-12-05 checkpoint")
# Store a layer's output channels adjacently for GPU threads. Layer norm
# vectors are unchanged. Read only tensor bytes, never deserialize pickle.
layers = [(96, 9), (96, 96), (96, 1), (96, 96), (96, 1), (384, 96),
          (96, 384), (96, 1), (96, 96), (3, 96), (96, 96), (3, 96)]
with ZipFile(checkpoint) as data, Path(__file__).with_name("weights.bin").open("wb") as out:
    for i, (rows, cols) in enumerate(layers):
        weights = data.read(f"archive/data/{2*i}")
        bias = data.read(f"archive/data/{2*i+1}")
        assert len(weights) == 4*rows*cols and len(bias) == 4*rows
        print(i, out.tell()//4, rows, cols)
        for c in range(cols):
            for r in range(rows):
                start = 4 * (r*cols + c)
                out.write(weights[start:start+4])
        out.write(bias)
