"""Verify boundaries with Cargo's local dependency graph. Does not build any crate."""
import argparse
import json
import os
import shutil
import tempfile
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def metadata(manifest):
    return json.loads(subprocess.check_output(
        ["cargo", "metadata", "--manifest-path", str(manifest), "--no-deps",
         "--locked", "--format-version", "1"], cwd=ROOT))


def runtime_dependencies(package):
    # Cargo metadata lists optional dependencies even when their feature is off.
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "-p", package, "--depth", "workspace",
         "--edges", "normal,build", "--prefix", "none", "--format", "{p}"],
        cwd=ROOT, encoding="utf-8")
    return {line.split()[0] for line in tree.splitlines() if line.strip()} - {package}


def verify_build_guide(guide):
    text = guide.read_text(encoding="utf-8") if guide.is_file() else ""
    for command in ("cargo astrae check", "cargo astrae test"):
        if command not in text:
            raise ValueError(f"{guide} must document '{command}'")


def verify():
    verify_build_guide(ROOT / "AGENTS.md")
    verify_build_guide(ROOT / "crates/editor/templates/project-agents.md")
    engine = metadata(ROOT / "Cargo.toml")
    packages = {package["name"]: package for package in engine["packages"]}
    crates = (ROOT / "crates").resolve()
    for name, package in packages.items():
        if crates not in Path(package["manifest_path"]).resolve().parents:
            raise ValueError(f"External project {name} joined the engine workspace")
        for dep in package["dependencies"]:
            if dep.get("path") and crates not in Path(dep["path"]).resolve().parents:
                raise ValueError(f"{name} depends on external project {dep['name']}")

    def closure(start):
        seen = set()
        todo = [start]
        while todo:
            name = todo.pop()
            if name in seen:
                continue
            seen.add(name)
            # Vendored PhotoCraft is a separate workspace, like a registry dependency.
            if name not in packages and name.startswith("photocraft-"):
                continue
            if name not in packages:
                raise ValueError(f"Unexpected dependency outside the workspace: {name}")
            todo.extend(dep["name"] for dep in packages[name]["dependencies"]
                        if dep.get("path") and dep["kind"] != "dev")
        return seen - {start}

    tools = {"astrae", "astrae-editor", "astrae-mcp"}
    for name in packages.keys() - tools:
        invalid = closure(name) & tools
        if invalid:
            raise ValueError(f"Library {name} depends on application {invalid}")
    optional = {"astrae-dialogue", "astrae-level", "astrae-physics", "astrae-navigation"}
    runtime = runtime_dependencies("astrae")
    for name in ["astrae", "astrae-ecs", "astrae-assets", "astrae-render"]:
        dependencies = runtime if name == "astrae" else closure(name)
        if attached := dependencies & optional:
            raise ValueError(f"{name} pulls in optional dependencies {attached}")
    if "astrae-render" in closure("astrae-dialogue"):
        raise ValueError("Dialogue playback must work without a renderer")
    if "astrae-paint" in runtime or any(dep.startswith("photocraft-") for dep in runtime):
        raise ValueError("The player must not load the image editor")
    bridge = {"astrae-editor-protocol", "astrae-editor-ipc"}
    for name in ("astrae", "astrae-ecs", "astrae-render", "astrae-assets", "astrae-dialogue"):
        if attached := closure(name) & bridge:
            raise ValueError(f"{name} must not pull in the editor bridge: {attached}")
    for name, other in [("astrae-editor", "astrae-mcp"), ("astrae-mcp", "astrae-editor")]:
        if other in closure(name) or not bridge <= closure(name):
            raise ValueError(f"{name} must use the shared protocol without importing {other}")
    if closure("astrae-editor-protocol"):
        raise ValueError("Editor protocol must remain independent of engine libraries")
    for project in sorted((ROOT / "games").glob("*/")):
        manifest = project / "Cargo.toml"
        if not manifest.is_file() and not (project / "project.astraengine").is_file():
            continue
        verify_build_guide(project / "AGENTS.md")
        if not manifest.is_file():
            continue
        game = metadata(manifest)
        if Path(game["workspace_root"]).resolve() != manifest.parent.resolve():
            raise ValueError(f"{manifest} must be an independent workspace")
        print(f"{manifest.parent.name} is standalone")
    print(f"{len(packages)} engine packages, default runtime imports {sorted(runtime)}")



def verify_player(executable):
    """Exercise real dispatch without starting a game window or mutating a project."""
    with tempfile.TemporaryDirectory(prefix="astrae-dispatch-") as tmp:
        folder = Path(tmp)
        player = folder / executable.name
        shutil.copy2(executable, player)
        project = folder / "Пример"
        assets = project / "content" / "art"
        assets.mkdir(parents=True)
        scene = assets / "проверка.scene"
        scene.write_text("{}", encoding="utf-8")
        snapshot = folder / "temporary.scene"
        snapshot.write_text("{}", encoding="utf-8")
        manifest = project / "project.astraengine"
        manifest.write_text(json.dumps({"version": 1, "title": "Demo",
            "asset_root": "content/art", "game": "sample"}), encoding="utf-8")
        probe = folder / ("astrae-game-sample" + executable.suffix)
        source = folder / "probe.rs"
        source.write_text("""
use std::{env, path::PathBuf};
fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    assert_eq!(args.len(), 4);
    assert_eq!(args[0], "--scene");
    assert_eq!(args[2], "--asset-root");
    for (index, wanted) in [(1, "EXPECTED_SCENE"),(3, "EXPECTED_ROOT")] {
        assert_eq!(PathBuf::from(&args[index]).canonicalize().unwrap(),
            PathBuf::from(env::var_os(wanted).unwrap()).canonicalize().unwrap());
    }
    println!("game-ran");
}
""", encoding="utf-8")
        subprocess.run(["rustc", "--edition", "2024", str(source), "-o", str(probe)],
                       cwd=folder, check=True)
        for path, args in [(scene, []), (snapshot, ["--asset-root", assets])]:
            result = subprocess.run([player, "--scene", path, *args], cwd=folder,
                env={**os.environ, "EXPECTED_SCENE": str(path), "EXPECTED_ROOT": str(assets)},
                capture_output=True, timeout=15, check=True)
            if b"game-ran" not in result.stdout:
                raise RuntimeError("Missing player invocation")
        # An executable placed among the project's assets must not be selected.
        probe.rename(assets / probe.name)
        result = subprocess.run([player, "--scene", scene], cwd=folder,
            capture_output=True, timeout=15)
        if not result.returncode or b"astrae-game-sample" not in result.stderr:
            raise RuntimeError("Missing game must report the expected executable")
        print("Scene and external snapshot reached the installed player. Missing player reported.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--player", type=Path, help="also verify the compiled Astrae player")
    args = parser.parse_args()
    verify()
    if args.player:
        verify_player(args.player.resolve(strict=True))
