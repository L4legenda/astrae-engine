r"""Measure idle, active and instrumented Astrae Editor windows on Windows.

python ai-tests/mcp/profile_editor.py BASELINE_BIN CANDIDATE_BIN OUTPUT --rounds 5
Only the test window is asked to redraw. No keyboard, desktop pointer or user
project is used. The profile CSV files, per-run metrics and summaries stay in OUTPUT.
"""

from __future__ import annotations

import argparse
import csv
import ctypes
import json
import math
import os
import statistics
import threading
import time
from contextlib import contextmanager
from pathlib import Path

from client import REPO, Client, editor, sandbox
from visual import fixture_window, lower_fixture

VARIANTS = ("baseline", "disabled", "connected")


def quantile(values, fraction=0.5):
    if not values:
        return None
    ordered = sorted(values)
    x = (len(values) - 1) * fraction
    lower = math.floor(x)
    return round(ordered[lower] + (ordered[math.ceil(x)] - ordered[lower]) * (x - lower), 4)


def summarize(rows):
    assert len(rows) >= 10
    frame = [float(s["interval_ms"]) for s in rows]

    def values(field):
        return [float(s[field]) for s in rows if s[field] != ""]

    cpu = [float(s["cpu_ms"]) - float(s["acquire_ms"]) for s in rows]
    gpu = [
        float(s["gpu_viewport_ms"]) + float(s["gpu_ui_ms"])
        for s in rows
        if s["gpu_viewport_ms"] and s["gpu_ui_ms"]
    ]
    captured = [float(s["capture_ms"]) for s in rows if s["capture"] == "1"]
    return {
        "first": int(rows[0]["frame"]),
        "last": int(rows[-1]["frame"]),
        "count": len(rows),
        "size": [int(rows[0]["width"]), int(rows[0]["height"])],
        "p50": quantile(frame),
        "p95": quantile(frame, 0.95),
        "p99": quantile(frame, 0.99),
        "pct_above_16_7": round(100 * sum(f > 16.7 for f in frame) / len(frame), 3),
        "frame_rate": round(1000 / statistics.mean(frame), 3),
        "cpu_p50": quantile(values("cpu_ms")),
        "acquire_p50": quantile(values("acquire_ms")),
        "cpu_excl_acquire_p50": quantile(cpu),
        "cpu_excl_acquire_p95": quantile(cpu, 0.95),
        "ui_layout_p50": quantile(values("ui_layout_ms")),
        "gpu_samples": len(gpu),
        "gpu_p50": quantile(gpu),
        "gpu_p95": quantile(gpu, 0.95),
        "gpu_ui_p50": quantile(values("gpu_ui_ms")),
        "gpu_view_p50": quantile(values("gpu_viewport_ms")),
        "captures": len(captured),
        "capture_cpu_p50": quantile(captured),
        "capture_cpu_p95": quantile(captured, 0.95),
    }


class Samples:
    def __init__(self, process, path):
        self.process, self.path = process, path

    def rows(self):
        assert self.process.poll() is None, f"Editor exited ({self.process.returncode})"
        if not self.path.is_file():
            return []
        data = self.path.read_bytes()
        # Writes are flushed once per sample. Wait for complete rows if a write is in flight.
        lines = data[: data.rfind(b"\n") + 1].decode("ascii").splitlines()
        return sorted(
            [s for s in csv.DictReader(lines) if s["presented"] == "1" and s["interval_ms"]],
            key=lambda s: int(s["frame"]),
        )

    def wait(self, start, count):
        deadline = time.monotonic() + 35
        while time.monotonic() < deadline:
            rows = self.rows()[start:]
            if len(rows) >= count:
                return rows[:count]
            time.sleep(0.07)
        raise TimeoutError(f"Missing frames in {self.path}")

    def record(self, count, warmup=12):
        start = len(self.rows()) + warmup
        return summarize(self.wait(start, count))


@contextmanager
def repaint_fixture(process):
    # WM_PAINT drives exactly the same work on both builds, even when the
    # window has settled and egui only schedules a slow background animation.
    hwnd = fixture_window(process.pid)
    done = threading.Event()

    def paint():
        while not done.is_set() and process.poll() is None:
            ctypes.windll.user32.InvalidateRect(hwnd, None, False)
            time.sleep(0.003)

    thread = threading.Thread(target=paint, daemon=True)
    thread.start()
    try:
        yield
    finally:
        done.set()
        thread.join()


def instrumented(samples, c, frames, captures):
    tab = c.call("editor_state")["tab"]
    live = c.call("test_start", mode="live", tab_id=tab["tab_id"], expected_revision=tab["revision"])
    test = live["test_id"]
    frame = c.call("ui_inspect", test_id=test)

    def motion_info(mode):
        # A repeatable hover over the same logical target. These are real
        # editor frames including wgpu composition, with no PNG encoding.
        return [
            {"op": "hover", "target": "scene.viewport"},
            *[{"op": "wait_for", "frames": 90, "timeout_ms": 14000} for _ in range(mode)],
        ]

    start = len(samples.rows())
    data = c.call(
        "ui_run",
        test_id=test,
        frame_id=frame["frame_id"],
        steps=motion_info(math.ceil((frames + 25) / 90)),
    )
    live_work = summarize(samples.wait(start + 12, frames))
    assert not data["frames"] and not live_work["captures"]
    elapsed = []
    c.call("capture", test_id=test, target="window")
    time.sleep(0.12)
    start = len(samples.rows())
    for _ in range(captures):
        now = time.perf_counter()
        shot = c.call("capture", test_id=test, target="window")
        elapsed.append(1000 * (time.perf_counter() - now))
        assert not shot["resources_pending"]
        c.images.clear()
    time.sleep(0.12)
    series = samples.rows()[start:]
    taken = [i for i, row in enumerate(series) if row["capture"] == "1"]
    assert len(taken) == captures, (len(taken), captures)
    costs = summarize(series[: taken[-1] + 1])
    costs.update(png_rpc_p50=quantile(elapsed), png_rpc_p95=quantile(elapsed, 0.95))
    c.call("test_end", test_id=test)

    # A continuously rendering offscreen copy runs alongside the same
    # WM_PAINT load in the visible fixture. Stop the workload after sampling.
    info = c.call(
        "test_start",
        path="main.scene",
        width=frame["size"][0],
        height=frame["size"][1],
        scale=frame["scale"],
    )
    job = c.raw("ui_run", test_id=info["test_id"], frame_id=info["frame_id"], steps=motion_info(90))
    assert job["status"] == "accepted", job
    concurrent = samples.record(frames, warmup=24)
    pending = c.raw("job_status", request_id=job["request_id"])
    assert pending["status"] in ("accepted", "running"), pending["status"]
    final = c.finish(c.raw("job_cancel", request_id=job["request_id"]))
    assert final["status"] in ("cancelled", "partial"), final
    assert c.call("test_end", test_id=info["test_id"])["copy_removed"]
    return {"live": live_work, "capture": costs, "background": concurrent}


def execute(binaries, root, variant, frames, captures):
    project, env = sandbox(root)
    path = root / "frames.csv"
    mcp = variant == "connected"
    with editor(
        binaries / "astrae-editor.exe",
        project,
        env,
        "--profile-frames",
        str(path),
        "--ui-scale",
        "1",
        mcp=mcp,
    ) as proc:
        samples = Samples(proc, path)
        c = Client(binaries / "astrae-mcp.exe", project, env) if mcp else None
        try:
            if c:
                c.wait_for_editor(proc)
                c.call("editor_state")
            samples.wait(0, 2)
            lower_fixture(proc.pid)
            samples.wait(0, 28)
            idle = samples.record(40, warmup=5)
            assert not idle["captures"]
            with repaint_fixture(proc):
                active = samples.record(frames, warmup=24)
                assert not active["captures"]
                results = {"idle-" + variant: idle, variant: active}
                if c:
                    results.update(instrumented(samples, c, frames, captures))
        finally:
            if c:
                c.close()
    (root / "result.json").write_text(json.dumps(results, indent=2), encoding="utf8")
    return results


def aggregate(out, results):
    report = {}
    sizes = set()
    for name in sorted({key for row in results for key in row}):
        group = [r[name] for r in results if name in r]
        sizes.update(tuple(r["size"]) for r in group)
        keys = group[0].keys() - {"first", "last", "size"}

        def median(k, group=group):
            return quantile([r[k] for r in group if r.get(k) is not None])

        report[name] = {"runs": len(group), **{k: median(k) for k in sorted(keys)}}
        report[name]["p50_range"] = [min(r["p50"] for r in group), max(r["p50"] for r in group)]
    assert len(sizes) == 1, sizes
    data = {"size": list(next(iter(sizes))), "summary": report, "samples": results}
    (out / "profile-comparison.json").write_text(json.dumps(data, indent=2), encoding="utf8")
    keys = [
        "runs",
        "p50",
        "p95",
        "p99",
        "pct_above_16_7",
        "cpu_p50",
        "cpu_excl_acquire_p50",
        "gpu_p50",
        "capture_cpu_p50",
        "png_rpc_p50",
    ]
    with (out / "summary.csv").open("w", encoding="utf8", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["variant", *keys])
        for name in [*("idle-" + v for v in VARIANTS), *VARIANTS, "live", "capture", "background"]:
            writer.writerow([name, *[report[name].get(k) for k in keys]])
    print((out / "summary.csv").read_text(encoding="utf8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--frames", type=int, default=180)
    parser.add_argument("--captures", type=int, default=12)
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("This profile uses WM_PAINT on a test window on Windows.")
    out = args.out.resolve()
    if out.is_relative_to(REPO):
        parser.error("Please use a fresh directory outside the engine repository.")
    if args.rounds < 1 or not 30 <= args.frames <= 1200 or args.captures < 5:
        parser.error("Use 30-1200 frames, at least one round and five captures.")
    out.mkdir(parents=True, exist_ok=False)
    results = []
    for n in range(args.rounds):
        for variant in VARIANTS if n % 2 == 0 else reversed(VARIANTS):
            binaries = args.baseline if variant == "baseline" else args.candidate
            print(f"Round {n + 1}: {variant}", flush=True)
            results.append(
                execute(
                    binaries.resolve(),
                    out / f"{n + 1:02d}-{variant}",
                    variant,
                    args.frames,
                    args.captures,
                )
            )
    aggregate(out, results)


if __name__ == "__main__":
    main()
