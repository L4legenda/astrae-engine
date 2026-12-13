import argparse
from pathlib import Path
import re
from statistics import median
import subprocess

ROOT = Path(__file__).resolve().parents[1]
COUNTS = (1000, 10000)
METRICS = ("ECS update", "CPU prep", "CPU record", "CPU submit", "GPU pass")
HEADER = re.compile(r"^(\d+) objects \| all variants pixel-identical", re.M)


def check_run(report):
    sections = HEADER.split(report)[1:]
    if len(sections) != 4:
        raise ValueError("Both benchmark scenes must pass pixel validation")
    results = {}
    for count, section in zip(sections[::2], sections[1::2]):
        line = next(line for line in section.splitlines() if line.startswith("static "))
        times, counts = line.split("/", 5), line.split()[-3:]
        split = re.findall(r"(\d+\.\d+)\s*/\s*(\d+\.\d+)", line)
        if len(times) != 6 or len(split) != len(METRICS):
            raise ValueError(f"Unexpected timing row: {line}")
        results[int(count)] = (tuple(tuple(map(float, pair)) for pair in split), tuple(map(float, counts)))
    if set(results) != set(COUNTS):
        raise ValueError("Unexpected benchmark scenes")
    return results


def main():
    parser = argparse.ArgumentParser(description="Compare the built-in static benchmark of two Astrae builds.")
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", default=5, type=int)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    records = {label: [] for label in ("before", "after")}
    binaries = {"before": args.before.resolve(), "after": args.after.resolve()}
    for number in range(1, args.rounds + 1):
        order = tuple(binaries) if number % 2 else tuple(reversed(binaries))
        for label in order:
            run = subprocess.run([binaries[label], "--benchmark"], cwd=ROOT, check=True, capture_output=True, text=True)
            (args.output / f"static-{label}-{number}.txt").write_text(run.stdout, encoding="utf-8")
            records[label].append(check_run(run.stdout))
            print(f"{label} round {number} passed", flush=True)

    lines = ["Static Vulkan benchmark, 1920x1080",
             f"Medians of {args.rounds} runs per build, alternating order. Times in ms (p50 / p95)."]
    for count in COUNTS:
        samples = {label: [r[count] for r in results] for label, results in records.items()}
        counts = {frame_counts for entries in samples.values() for _, frame_counts in entries}
        if len(counts) != 1:
            raise ValueError(f"Static instance or draw counts changed for {count} objects")
        visible, submitted, draws = counts.pop()
        lines += ["", f"{count} objects | visible {visible}, submitted {submitted}, draw calls {draws}",
                  f"{'Stage':<15} {'Before':>17} {'After':>17}"]
        for index, name in enumerate(METRICS):
            values = []
            for label in ("before", "after"):
                pair = [median(timing[index][rank] for timing, _ in samples[label]) for rank in (0, 1)]
                values.append(f"{pair[0]:.3f} / {pair[1]:.3f}")
            lines.append(f"{name:<15} {values[0]:>17} {values[1]:>17}")
    report = "\n".join(lines) + "\n"
    (args.output / "static-comparison.txt").write_text(report, encoding="utf-8")
    print(report)


if __name__ == "__main__":
    main()

