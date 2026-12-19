"""Recompute the two reference points in nedo.rs from the original FP32 archive.

For maintainers only. Uses NumPy in FP64, never the packed weights or WGSL.
Run with python3 nedo_reference.py /path/to/checkpoints/2026-12-05.pt.
"""

import math
import sys
from zipfile import ZipFile

import numpy as np


def reference(path):
    with ZipFile(path) as archive:
        data = [
            np.frombuffer(archive.read(f"archive/data/{i}"), dtype="<f4").astype(np.float64)
            for i in range(24)
        ]

    def linear(x, layer):
        w, b = data[2 * layer : 2 * layer + 2]
        return x @ w.reshape(len(b), -1).T + b

    def norm(x, layer):
        weight, bias = data[2 * layer : 2 * layer + 2]
        mean = x.mean(axis=1, keepdims=True)
        variance = x.var(axis=1, keepdims=True)
        return (x - mean) / np.sqrt(variance + 1e-5) * weight + bias

    def silu(x):
        return x / (1 + np.exp(-x))

    def gelu(x):
        return x * 0.5 * (1 + np.vectorize(math.erf)(x / math.sqrt(2)))

    # Two triangles sharing edge (0,3). Only the bending spring joins (1,2).
    rest = np.array([[0, 0, 0], [0.5, 0, 0], [0, 0, 0.5], [0.5, 0, 0.5]])
    mass = np.array([2, 1, 1, 2]) * (0.125 * 0.25 / 3)
    adjacency = np.ones((4, 4))
    adjacency[1, 2] = adjacency[2, 1] = 0
    adjacency /= adjacency.sum(axis=1, keepdims=True)
    predicted = rest.copy()
    predicted[:2, 1] = 0.02
    predicted[2:, 1] = -9.81 / 60**2
    x = predicted.copy()
    previous = np.zeros_like(x)
    update = np.zeros_like(x)
    scale = np.full((1, 3), 1e-4)

    for _ in range(3):
        gradient = (x - predicted) * mass[:, None] * 60**2
        for i in (2, 3):
            for j in range(4):
                if i == j:
                    continue
                d = x[i] - x[j]
                hz = 160.0 if adjacency[i, j] else 2.5
                stiffness = (math.tau * hz) ** 2 / (1 / mass[i] + 1 / mass[j])
                gradient[i] += stiffness * (
                    1 - np.linalg.norm(rest[i] - rest[j]) / np.linalg.norm(d)
                ) * d
        rms = np.sqrt(np.mean(gradient[2:] ** 2))
        features = np.hstack([gradient / rms, previous / rms, update / scale])
        h = linear(silu(linear(10 * np.tanh(features / 10), 0)), 1)
        h += linear(adjacency @ norm(h, 2), 3)
        h += linear(gelu(linear(norm(h, 4), 5)), 6)
        v = norm(h, 7)
        direction = np.tanh(linear(silu(linear(v, 8)), 9))
        control = linear(silu(linear(v.mean(axis=0, keepdims=True), 10)), 11)
        scale = np.clip(scale * np.exp(2 * np.tanh(control / 2) - 1), np.exp(-20), 0.125)
        update = scale * direction
        update[:2] = 0
        x += update
        previous = gradient
    return x[2:]


if __name__ == "__main__":
    print(reference(sys.argv[1]).tolist())
