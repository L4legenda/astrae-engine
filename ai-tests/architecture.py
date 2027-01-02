"""Verify boundaries with Cargo's local dependency graph. Does not build any crate."""
import argparse
import json
import os
import re
import shutil
import tempfile
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def metadata(manifest):
    return json.loads(subprocess.check_output(
        ["cargo", "metadata", "--manifest-path", str(manifest), "--no-deps",
         "--locked", "--format-version", "1"], cwd=ROOT))


def runtime_dependencies(package, *, workspace_only=True):
    depth = ["--depth", "workspace"] if workspace_only else []
    # Cargo metadata lists optional dependencies even when their feature is off.
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "-p", package, *depth,
         "--edges", "normal,build", "--prefix", "none", "--format", "{p}"],
        cwd=ROOT, encoding="utf-8")
    return {line.split()[0] for line in tree.splitlines() if line.strip()} - {package}


def verify_build_guide(guide):
    text = guide.read_text(encoding="utf-8") if guide.is_file() else ""
    for command in ("cargo astrae check", "cargo astrae test"):
        if command not in text:
            raise ValueError(f"{guide} must document '{command}'")


def verify():
    if (ROOT / "games").exists():
        raise ValueError("Keep game projects outside the engine checkout")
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
    # A tool must not depend on another executable to use its implementation.
    for name in tools:
        if coupled := closure(name) & tools:
            raise ValueError(f"{name} imports applications {coupled}")
    for name in ("astrae-runtime", "astrae-headless", "astrae-mcp"):
        if attached := closure(name) & {"astrae-platform", "astrae-paint", "astrae-editor"}:
            raise ValueError(f"{name} pulls in desktop or editor code {attached}")
    for name in ("astrae-assets", "astrae-render", "astrae-runtime", "astrae-ecs"):
        if "astrae-headless" in closure(name):
            raise ValueError(f"{name} must not import a session host")
    # Check the resolved graph too. A transitive dependency can reintroduce
    # a window system without importing an application crate directly.
    windowing = {"winit", "egui-winit", "eframe"}
    if attached := runtime_dependencies("astrae-mcp", workspace_only=False) & windowing:
        raise ValueError(f"MCP simulation must be windowless: {attached}")
    if "astrae-headless" not in closure("astrae-mcp"):
        raise ValueError("Use the headless session for MCP simulation")
    if attached := closure("bevy-scene-format") - {"astrae-io"}:
        raise ValueError(f"Scene I/O must stay independent of higher engine layers: {attached}")
    if attached := closure("astrae-web") & (optional | bridge | {"astrae-platform", "astrae-paint"}):
        raise ValueError(f"The standard web player pulls in optional or desktop dependencies: {attached}")
    for name in ("astrae-clock", "astrae-ecs", "astrae-navigation", "astrae-io"):
        if closure(name):
            raise ValueError(f"{name} must stay independent of higher engine layers")
    print(f"{len(packages)} engine packages, default runtime imports {sorted(runtime)}")


def verify_project(project, player=None):
    """Check a separately supplied project without running anything from it."""
    project = project.resolve(strict=True)
    if ROOT == project or ROOT in project.parents:
        raise ValueError("Expected a project outside the Astrae checkout")
    config = json.loads((project / "project.astraengine").read_bytes())
    asset_root = config.get("asset_root")
    if not isinstance(asset_root, str) or not asset_root:
        raise ValueError("Expected a relative project asset root")
    folder = Path(asset_root)
    if folder.anchor or ".." in folder.parts:
        raise ValueError("Invalid project asset root")
    assets = (project / folder).resolve(strict=True)
    if not assets.is_dir() or project not in assets.parents:
        raise ValueError("Invalid project asset root")
    game_id = config.get("game")
    if game_id is not None and (
        not isinstance(game_id, str) or not re.fullmatch(r"[a-zA-Z0-9_-]{1,64}", game_id)
    ):
        raise ValueError("Invalid game identifier")
    manifest = project / "Cargo.toml"
    if manifest.is_file():
        game = metadata(manifest)
        if Path(game["workspace_root"]).resolve() != project:
            raise ValueError(f"{manifest} must be an independent workspace")
        bins = {target["name"] for package in game["packages"]
                for target in package["targets"] if "bin" in target["kind"]}
        if game_id and f"astrae-game-{game_id}" not in bins:
            raise ValueError(f"Missing F5 target astrae-game-{game_id}")
        for package in game["packages"]:
            for dep in package["dependencies"]:
                if dep["name"] in {"astrae-editor", "astrae-mcp"} and dep["kind"] != "dev":
                    raise ValueError(f"{package['name']} depends on a desktop tool")
    if player and game_id:
        plugin = player.with_name(f"astrae-game-{game_id}{player.suffix}")
        if not plugin.is_file():
            raise ValueError(f"Missing installed game player: {plugin}")
    print(f"{project.name} is standalone")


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
    parser.add_argument("--project", action="append", type=Path, default=[],
                        help="also verify an independent project and its game target")
    args = parser.parse_args()
    verify()
    for project in args.project:
        verify_project(project, args.player)
    if args.player:
        verify_player(args.player.resolve(strict=True))
