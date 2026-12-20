"""Preview or trim old rustc variants in the host debug/incremental cache."""

import argparse
import json
import os
import re
import stat
import subprocess
import time
from collections import Counter
from contextlib import contextmanager, nullcontext
from dataclasses import dataclass, field
from pathlib import Path

MIB = 1024**2
HOUR_NS = 3600 * 10**9
VARIANT = re.compile(r"\w+-[a-z0-9]{13}")
SESSION = re.compile(r"(s-[a-z0-9]+-[a-z0-9]+)-[a-z0-9]{25}")
PRODUCT = re.compile(
    r"(dep-graph|work-products|query-cache|thin-lto-past-keys)\.bin"
    r"|metadata\.rmeta|[a-z0-9]{25}\.(o|pre-lto\.bc)"
)


def build_directory():
    output = subprocess.check_output(
        ["cargo", "metadata", "--frozen", "--no-deps", "--format-version", "1"]
    )
    metadata = json.loads(output)
    return Path(metadata.get("build_directory") or metadata["target_directory"])


def redirected(info):
    # Windows junctions can look like directories even with follow_symlinks=False.
    return stat.S_ISLNK(info.st_mode) or (
        os.name == "nt" and info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT
    )


def plain(path, kind):
    info = path.lstat()
    if not kind(info.st_mode) or redirected(info):
        raise ValueError(f"Unexpected file type or link: {path}")
    return info


def cache_sizes(target):
    """Count hard links once in the total and once in each overlapping subset."""
    plain(target, stat.S_ISDIR)
    directories = ("debug/deps", "debug/build", "debug/incremental", "release")
    extensions = ("*.pdb", "*.rlib", "*.exe")
    groups = {name: {} for name in ("Total", *directories, *extensions)}
    pending = [target]
    while pending:
        parent = pending.pop()
        parts = parent.relative_to(target).parts
        group = "release" if parts[:1] == ("release",) else "/".join(parts[:2])
        try:
            entries = list(parent.iterdir())
        except FileNotFoundError:
            continue  # A concurrent build can move an entire session during a report.
        for path in entries:
            try:
                info = path.lstat()
            except FileNotFoundError:
                continue
            if redirected(info):
                continue
            if stat.S_ISDIR(info.st_mode):
                pending.append(path)
            elif stat.S_ISREG(info.st_mode):
                key = (info.st_dev, info.st_ino)
                groups["Total"][key] = info.st_size
                if group in directories:
                    groups[group][key] = info.st_size
                extension = "*" + path.suffix.lower()
                if extension in extensions:
                    groups[extension][key] = info.st_size
    return {name: sum(files.values()) for name, files in groups.items()}


def check_fingerprints(profile):
    legacy = profile / ".fingerprint"
    if legacy.exists():
        plain(legacy, stat.S_ISDIR)
        return
    # Cargo 1.100 groups build outputs by package and compilation unit.
    build = profile / "build"
    plain(build, stat.S_ISDIR)
    for package in build.iterdir():
        if not re.fullmatch(r"[\w-]+", package.name):
            continue
        plain(package, stat.S_ISDIR)
        for unit in package.iterdir():
            if re.fullmatch(r"[0-9a-f]{16}", unit.name):
                plain(unit, stat.S_ISDIR)
                marker = unit / "fingerprint"
                if marker.exists():
                    plain(marker, stat.S_ISDIR)
                    return
    raise ValueError(f"No Cargo fingerprints in {profile}")


def check_root(target):
    root = target / "debug" / "incremental"
    if root.resolve(strict=True) != root:
        raise ValueError(f"Refusing a redirected cache path: {root}")
    for directory in (target, root.parent, root):
        plain(directory, stat.S_ISDIR)
    check_fingerprints(root.parent)
    plain(root.parent / ".cargo-build-lock", stat.S_ISREG)
    # Cargo can omit CACHEDIR.TAG when the output directory already existed.
    tag = target / "CACHEDIR.TAG"
    if tag.exists():
        plain(tag, stat.S_ISREG)
        if not tag.read_bytes().startswith(b"Signature: 8a477f597d28d172789f06886806bc55"):
            raise ValueError(f"Invalid cache tag: {tag}")
    else:
        info = target / ".rustc_info.json"
        plain(info, stat.S_ISREG)
        status = json.loads(info.read_bytes())
        if not isinstance(status, dict) or "rustc_fingerprint" not in status:
            raise ValueError(f"Unrecognized build directory: {target}")
    return root


@contextmanager
def build_lock(profile):
    # Cargo takes this lock for builds, including cargo check.
    with (profile / ".cargo-build-lock").open("r+b") as handle:
        try:
            if os.name == "nt":
                import msvcrt

                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl

                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            raise RuntimeError(f"Cannot lock {profile}. Is Cargo running?") from error
        yield  # Closing the handle releases the lock, including on errors.


@dataclass(frozen=True)
class CacheFile:
    identity: tuple[int, int]
    size: int
    modified: int
    # Removing a previous variant may reduce this count without changing the file.
    links: int = field(compare=False)

    @classmethod
    def read(cls, path):
        info = plain(path, stat.S_ISREG)
        return cls((info.st_dev, info.st_ino), info.st_size, info.st_mtime_ns, info.st_nlink)


@dataclass
class Variant:
    path: Path
    modified: int
    files: dict[Path, CacheFile]
    sessions: list[Path]

    def remove(self, root):
        # Delete only the files we recognized. A new file prevents rmdir.
        if self.path.parent != root or self.path.resolve(strict=True) != self.path:
            raise ValueError(f"Cache path changed: {self.path}")
        if inspect_variant(self.path) != self:
            raise ValueError(f"Cache contents changed: {self.path}")
        for path in self.files:
            path.unlink()
        for session in self.sessions:
            session.rmdir()
        self.path.rmdir()


def inspect_variant(path):
    if not VARIANT.fullmatch(path.name):
        return None
    modified = plain(path, stat.S_ISDIR).st_mtime_ns
    files = {}
    sessions = []
    for item in path.iterdir():
        if re.fullmatch(r"s-[a-z0-9]+-[a-z0-9]+\.lock", item.name):
            files[item] = CacheFile.read(item)
            continue
        match = SESSION.fullmatch(item.name)
        if not match:  # Includes unfinished -working sessions.
            return None
        modified = max(modified, plain(item, stat.S_ISDIR).st_mtime_ns)
        sessions.append(item)
        for product in item.iterdir():
            if not PRODUCT.fullmatch(product.name):
                return None
            files[product] = CacheFile.read(product)
        if item / "dep-graph.bin" not in files or not (path / (match[1] + ".lock")).exists():
            return None
    if not sessions:
        return None
    modified = max(modified, max(info.modified for info in files.values()))
    return Variant(path, modified, files, sorted(sessions))


def scan(root):
    variants = []
    skipped = 0
    for path in root.iterdir():
        try:
            variant = inspect_variant(path)
        except (FileNotFoundError, ValueError):
            variant = None
        if variant is None:
            skipped += 1
        else:
            variants.append(variant)
    return variants, skipped


def plan(variants, limit, cutoff):
    # Count each inode once. A hard link in deps/ may keep the bytes on disk.
    links = Counter()
    total = 0
    for variant in variants:
        for info in variant.files.values():
            if not links[info.identity]:
                total += info.size
            links[info.identity] += 1

    newest = Counter()
    eligible = []
    for variant in sorted(variants, key=lambda v: (v.modified, v.path.name), reverse=True):
        crate = variant.path.name.rsplit("-", 1)[0]
        newest[crate] += 1
        if newest[crate] > 2 and variant.modified < cutoff:
            eligible.append(variant)

    remaining = total
    reclaim = 0
    selected = []
    removed = Counter()
    for variant in reversed(eligible):
        if remaining <= limit:
            break
        selected.append(variant)
        for info in variant.files.values():
            key = info.identity
            removed[key] += 1
            if removed[key] == links[key]:
                remaining -= info.size
                if removed[key] == info.links:
                    reclaim += info.size
    return selected, total, remaining, reclaim


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--target-dir", type=Path, help="build directory (default: cargo metadata)")
    parser.add_argument(
        "--limit-mib", type=int, default=4096, help="soft budget in MiB (default: 4096)"
    )
    parser.add_argument(
        "--min-hours", type=int, default=24, help="minimum age in hours (default: 24)"
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--apply", action="store_true", help="delete selected variants")
    mode.add_argument("--dry-run", action="store_true", help="preview the plan (default)")
    parser.add_argument("--report", action="store_true", help="also show disk usage (preview only)")
    parser.add_argument("-v", "--verbose", action="store_true", help="list selected variants")
    args = parser.parse_args()
    if args.limit_mib < 0 or args.min_hours < 0:
        parser.error("The budget and minimum age must be non-negative.")
    if args.report and args.apply:
        parser.error("--report is read-only and cannot be combined with --apply.")
    try:
        target = (args.target_dir or build_directory()).absolute()
        if args.target_dir and not target.is_dir():
            raise ValueError(f"Build directory does not exist: {target}")
        if args.report and target.is_dir():
            print(f"{target} (subsets may overlap)")
            for name, size in cache_sizes(target).items():
                print(f"  {name:<20} {size / MIB:>10.1f} MiB")
        if not (target / "debug" / "incremental").exists():
            print(f"No debug/incremental cache under {target}.")
            return
        root = check_root(target)
        print(root)
        with build_lock(root.parent) if args.apply else nullcontext():
            variants, skipped = scan(root)
            now = time.time_ns()
            cutoff = now - args.min_hours * HOUR_NS
            selected, total, remaining, reclaim = plan(variants, args.limit_mib * MIB, cutoff)
            print(
                f"Recognized {len(variants)} variants, skipped {skipped}. "
                f"Budget {args.limit_mib} MiB. Minimum age {args.min_hours} h. "
                "Keep the newest two per crate."
            )
            print(
                f"Recognized cache {total / MIB:.1f} -> {remaining / MIB:.1f} MiB. "
                f"Estimated reclaim {reclaim / MIB:.1f} MiB."
            )
            if remaining > args.limit_mib * MIB:
                print("The protected variants exceed the budget.")
            for variant in selected:
                if args.verbose:
                    age = (now - variant.modified) / HOUR_NS
                    print(f"{age:8.1f} h  {variant.path.name}")
                if args.apply:
                    variant.remove(root)
            action = "Removed" if args.apply else "Dry run, would remove"
            noun = "variant" if len(selected) == 1 else "variants"
            print(f"{action} {len(selected)} {noun}.")
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Cannot manage the cache: {error}\n")


if __name__ == "__main__":
    main()
