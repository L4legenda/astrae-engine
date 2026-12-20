"""Run with python tools/test_cargo_cache.py. Uses only disposable caches."""

import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

import cargo_cache as cache


class CargoIntegrationTest(unittest.TestCase):
    def test_cargo_layout_and_fresh_build_after_trim(self):
        with tempfile.TemporaryDirectory() as tmp:
            project = Path(tmp).resolve()
            (project / "Cargo.toml").write_text(
                '[package]\nname = "cache-probe"\nversion = "0.1.0"\nedition = "2024"\n'
                "[workspace]\n[features]\na = []\nb = []\nc = []\n"
            )
            (project / "src").mkdir()
            source = project / "src" / "lib.rs"
            source.write_text("pub fn answer() -> u32 { 42 }\n")
            build = project / "build artifacts"
            env = {
                **os.environ,
                "CARGO_TARGET_DIR": str(project / "target"),
                "CARGO_BUILD_BUILD_DIR": str(build),
                "CARGO_INCREMENTAL": "1",
            }

            def run(*command):
                return subprocess.check_output(command, cwd=project, env=env, timeout=60)

            def compile_feature(feature):
                output = run(
                    "cargo",
                    "check",
                    "--quiet",
                    "--offline",
                    "--message-format=json",
                    "--features",
                    feature,
                )
                messages = [json.loads(line) for line in output.splitlines()]
                return [m["fresh"] for m in messages if m["reason"] == "compiler-artifact"]

            for feature in "abc":
                self.assertEqual(compile_feature(feature), [False])
            root = build / "debug" / "incremental"
            self.assertEqual(len(cache.scan(root)[0]), 3)
            command = [sys.executable, cache.__file__, "--min-hours", "0", "--limit-mib", "0"]
            self.assertIn(b"would remove 1", run(*command))
            self.assertIn(b"Removed 1", run(*command, "--apply"))
            self.assertEqual(len(cache.scan(root)[0]), 2)
            self.assertEqual(compile_feature("c"), [True])
            source.write_text("pub fn answer() -> u32 { 1234 }\n")
            self.assertEqual(compile_feature("c"), [False])


class CargoCacheTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.target = Path(temp.name).resolve() / "target"
        self.debug = self.target / "debug"
        self.root = self.debug / "incremental"
        self.root.mkdir(parents=True)
        (self.debug / ".fingerprint").mkdir()
        (self.debug / ".cargo-build-lock").touch()
        (self.target / "CACHEDIR.TAG").write_text("Signature: 8a477f597d28d172789f06886806bc55\n")

    def variant(self, index, name="demo"):
        path = self.root / f"{name}-{index:013d}"
        session = path / ("s-abc-def-" + "x" * 25)
        session.mkdir(parents=True)
        graph = session / "dep-graph.bin"
        graph.write_bytes(bytes(1024))
        lock = path / "s-abc-def.lock"
        lock.touch()
        timestamp = 1600000000 + index
        for item in (graph, lock, session, path):
            os.utime(item, (timestamp, timestamp))
        return path

    def cli(self, *options, expected=0):
        command = [sys.executable, cache.__file__, "--target-dir", self.target, *options]
        result = subprocess.run(command, capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def test_budget_age_and_two_newest_per_name(self):
        paths = [self.variant(i) for i in range(5)]
        self.variant(0, "other")
        variants, _ = cache.scan(self.root)
        selected, total, remaining, reclaim = cache.plan(variants, 5 * 1024, time.time_ns())
        self.assertEqual([v.path for v in selected], paths[:1])
        self.assertEqual((total, remaining, reclaim), (6144, 5120, 1024))
        selected, *_ = cache.plan(variants, 0, 1600000002 * 10**9)
        self.assertEqual([v.path for v in selected], paths[:2])
        selected, *_ = cache.plan(variants, 0, time.time_ns())
        self.assertEqual([v.path for v in selected], paths[:3])

    def test_preview_apply_and_repeat(self):
        paths = [self.variant(i) for i in range(4)]
        for relative in ("release/app.exe", "debug/deps/app.pdb", "results.txt"):
            file = self.target / relative
            file.parent.mkdir(exist_ok=True)
            file.write_bytes(b"keep")
        self.assertIn("would remove 0", self.cli())
        self.assertIn("would remove 2", self.cli("--limit-mib", "0"))
        preview = self.cli("--limit-mib", "0", "--dry-run", "-v")
        self.assertIn("would remove 2", preview)
        self.assertIn(f"h  {paths[0].name}", preview)
        self.assertNotIn(paths[2].name, preview)
        self.assertCountEqual(self.root.iterdir(), paths)
        self.assertIn("Removed 2", self.cli("--limit-mib", "0", "--apply"))
        self.assertCountEqual(self.root.iterdir(), paths[2:])
        self.assertIn("Removed 0", self.cli("--limit-mib", "0", "--apply"))
        for relative in ("release/app.exe", "debug/deps/app.pdb", "results.txt"):
            self.assertEqual((self.target / relative).read_bytes(), b"keep")

    def test_report_excludes_redirects_and_counts_hard_links_once(self):
        variants = [self.variant(i) for i in range(4)]
        (self.debug / "deps").mkdir()
        symbols = self.debug / "deps" / "app.pdb"
        symbols.write_bytes(bytes(cache.MIB))
        os.link(symbols, self.debug / "app.pdb")
        outside = self.target.parent / "outside"
        outside.mkdir()
        (outside / "other.pdb").write_bytes(bytes(cache.MIB))
        self.link_directory(outside, self.debug / "link")
        sizes = cache.cache_sizes(self.target)
        self.assertEqual(
            sizes["Total"], cache.MIB + 4096 + (self.target / "CACHEDIR.TAG").stat().st_size
        )
        self.assertEqual(sizes["debug/deps"], cache.MIB)
        self.assertEqual(sizes["*.pdb"], cache.MIB)
        self.assertEqual(sizes["debug/incremental"], 4096)
        self.assertIn("would remove 2", self.cli("--report", "--limit-mib", "0"))
        self.cli("--report", "--apply", "--limit-mib", "0", expected=2)
        self.assertCountEqual(self.root.iterdir(), variants)

    def test_report_handles_release_only(self):
        self.root.rmdir()
        (self.target / "release").mkdir()
        (self.target / "release" / "app.exe").write_bytes(bytes(cache.MIB))
        output = self.cli("--report")
        self.assertRegex(output, r"release\s+1\.0 MiB")
        self.assertRegex(output, r"\*\.exe\s+1\.0 MiB")
        self.assertIn("No debug/incremental", output)

    def test_shared_files(self):
        first = self.variant(0)
        graph = next(first.glob("*/dep-graph.bin"))
        outside = self.target / "keep"
        os.link(graph, graph.with_name("metadata.rmeta"))
        os.link(graph, outside)
        self.variant(1)
        self.variant(2)
        os.utime(graph.parent, (1600000000, 1600000000))
        variants, _ = cache.scan(self.root)
        selected, total, remaining, reclaim = cache.plan(variants, 0, time.time_ns())
        self.assertEqual((total, remaining, reclaim), (3072, 2048, 0))
        self.assertEqual([v.path for v in selected], [first])
        selected[0].remove(self.root)
        self.assertEqual(outside.read_bytes(), bytes(1024))

    def test_hard_links_across_two_selected_variants(self):
        paths = [self.variant(i) for i in range(4)]
        first, second = [next(p.glob("*/dep-graph.bin")) for p in paths[:2]]
        os.link(first, second.with_name("metadata.rmeta"))
        os.utime(second.parent, (1600000001, 1600000001))
        variants, _ = cache.scan(self.root)
        selected, total, remaining, reclaim = cache.plan(variants, 0, time.time_ns())
        self.assertEqual((total, remaining, reclaim), (4096, 2048, 2048))
        for variant in selected:
            variant.remove(self.root)
        self.assertCountEqual(self.root.iterdir(), paths[2:])

    def test_busy_build_refuses_to_delete(self):
        paths = [self.variant(i) for i in range(4)]
        with cache.build_lock(self.debug):
            result = self.cli("--limit-mib", "0", "--apply", expected=1)
        self.assertIn("Cannot lock", result)
        self.assertCountEqual(self.root.iterdir(), paths)

    def test_unfinished_unknown_and_changed_variants(self):
        working = self.variant(0)
        (working / "s-abc-def-working").mkdir()
        other = self.variant(1)
        snapshot = cache.inspect_variant(other)
        (snapshot.sessions[0] / "notes.txt").write_text("important")
        self.assertEqual(cache.scan(self.root), ([], 2))
        with self.assertRaises(ValueError):
            snapshot.remove(self.root)
        self.assertTrue((snapshot.sessions[0] / "dep-graph.bin").exists())

    def test_wrong_root_and_invalid_options(self):
        self.variant(0)
        self.cli("--target-dir", self.target / "missing", "--apply", expected=1)
        self.cli("--limit-mib", "-1", expected=2)
        self.cli("--min-hours", "-1", expected=2)
        self.cli("--app", expected=2)
        self.cli("--apply", "--dry-run", expected=2)
        (self.target / "CACHEDIR.TAG").write_text("unknown")
        self.cli("--apply", expected=1)
        (self.target / "CACHEDIR.TAG").unlink()
        self.cli("--apply", expected=1)
        (self.target / ".rustc_info.json").write_text('{"rustc_fingerprint":1}')
        self.assertEqual(cache.check_root(self.target), self.root)
        (self.debug / ".cargo-build-lock").unlink()
        self.cli("--apply", expected=1)

    def test_cargo_1100_layout_requires_a_unit_fingerprint(self):
        paths = [self.variant(i) for i in range(3)]
        (self.debug / ".fingerprint").rmdir()
        unit = self.debug / "build" / "example-lib" / "123456789abcdef0"
        (unit / "out").mkdir(parents=True)
        product = unit / "out" / "example.rlib"
        product.write_bytes(b"keep")
        self.cli("--apply", "--limit-mib", "0", expected=1)
        self.assertCountEqual(self.root.iterdir(), paths)
        (unit / "fingerprint").mkdir()
        self.assertEqual(cache.cache_sizes(self.target)["debug/build"], 4)
        self.assertEqual(cache.cache_sizes(self.target)["*.rlib"], 4)
        self.assertIn("Removed 1", self.cli("--apply", "--limit-mib", "0"))
        self.assertEqual(product.read_bytes(), b"keep")

    def link_directory(self, path, link):
        if os.name == "nt":
            # NTFS junctions work even without the symlink privilege.
            import _winapi

            _winapi.CreateJunction(str(path), str(link))
        else:
            link.symlink_to(path, target_is_directory=True)

    def test_directory_link_is_skipped(self):
        path = self.variant(0)
        link = self.root / "demo-zzzzzzzzzzzzz"
        self.link_directory(path, link)
        variants, skipped = cache.scan(self.root)
        self.assertEqual((len(variants), skipped), (1, 1))
        self.assertEqual(variants[0].path, path)

    def test_redirected_root_is_refused(self):
        paths = [self.variant(i) for i in range(4)]
        outside = self.target.parent / "other"
        self.root.rename(outside)
        self.link_directory(outside, self.root)
        self.cli("--limit-mib", "0", "--apply", expected=1)
        self.assertCountEqual(outside.iterdir(), [outside / p.name for p in paths])


if __name__ == "__main__":
    unittest.main()
