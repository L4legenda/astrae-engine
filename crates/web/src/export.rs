//! Native exporter. The web player and a custom game use the same shell and asset format.
use anyhow::{Context, Result, bail, ensure};
use astrae_assets::{
    Assets,
    authoring::resolve_asset_ref,
    files,
    project::{MANIFEST, PlayerWindow},
};
use serde::Deserialize;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

mod pack;
const TARGET: &str = "wasm32-unknown-unknown";
const BINDGEN: &str = "0.2.130";
const HELP: &str = "cargo astrae web --project DIR [--scene FILE] [--out DIR]\ncargo astrae web --serve DIR [--port 8080]";

#[derive(Deserialize)]
struct Project {
    version: u32,
    title: String,
    asset_root: String,
    game: Option<String>,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    scenes: Vec<Scene>,
}
#[derive(Deserialize, Default)]
struct Settings {
    #[serde(default)]
    window: PlayerWindow,
    play_from_menu: Option<bool>,
}
#[derive(Deserialize)]
struct Scene {
    file: String,
    uid: Option<String>,
}

fn startup(project: &Project, root: &Path, scene: Option<String>) -> Result<String> {
    if let Some(file) = scene {
        ensure!(
            files::is_portable_asset_path(&file) && files::is_scene_or_json(Path::new(&file)),
            "Для --scene укажите относительный путь к сцене от корня ресурсов"
        );
        let path = resolve_asset_ref(root, Path::new(&file), None)
            .with_context(|| format!("Не найдена стартовая сцена «{file}»"))?;
        ensure!(path.is_file(), "Не найден файл сцены {file}");
        return files::portable_asset_path(path.strip_prefix(root)?)
            .context("Недопустимый путь к сцене");
    }
    for entry in &project.scenes {
        ensure!(
            files::is_portable_asset_path(&entry.file),
            "Недопустимый путь к сцене в project.astraengine"
        );
        if let Ok(path) = resolve_asset_ref(root, Path::new(&entry.file), entry.uid.as_deref())
            && path.is_file()
        {
            return files::portable_asset_path(path.strip_prefix(root)?)
                .context("Недопустимый путь к сцене");
        }
    }
    if root.join("main.scene").is_file() {
        return Ok("main.scene".into());
    }
    if project.game.is_some() {
        return Ok(String::new());
    }
    bail!("Укажите стартовую сцену в настройках проекта или через --scene")
}

fn bindgen(target: &Path) -> Result<PathBuf> {
    let name = format!("wasm-bindgen{}", env::consts::EXE_SUFFIX);
    let local = target.join("web-tools").join(BINDGEN).join(&name);
    let tool = env::var_os("ASTRAE_WASM_BINDGEN")
        .map(PathBuf::from)
        .unwrap_or_else(|| if local.is_file() { local } else { name.into() });
    let hint = format!(
        "Для сборки Web нужен wasm-bindgen {BINDGEN}. Установите его командой cargo install wasm-bindgen-cli --version ={BINDGEN} --locked"
    );
    let version = Command::new(&tool)
        .arg("--version")
        .output()
        .with_context(|| hint.clone())?;
    ensure!(
        version.status.success()
            && String::from_utf8_lossy(&version.stdout)
                .split_whitespace()
                .nth(1)
                == Some(BINDGEN),
        "{hint}"
    );
    Ok(tool)
}

fn compile(dir: &Path, custom: bool, out: &Path) -> Result<()> {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let exe = env::current_exe()?;
    let target = exe.ancestors().nth(2).context("Не найден target")?;
    let tool = bindgen(target)?;
    let bin = if custom {
        "astrae-web-game"
    } else {
        "astrae-web"
    };
    // This command is already running inside the cargo astrae wrapper.
    let mut cmd = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cmd.current_dir(engine)
        .args([
            "build",
            "--release",
            "--locked",
            // Export only. Keep the editor, tests and native builds on their usual targets.
            // glam and the image decoders select their WebAssembly vector paths at compile time.
            "--config",
            r#"target.wasm32-unknown-unknown.rustflags=["-Ctarget-feature=+simd128"]"#,
            "--target",
            TARGET,
            "--target-dir",
        ])
        .arg(target)
        .args(["--bin", bin]);
    if custom {
        ensure!(
            dir.join("Cargo.toml").is_file(),
            "Нужен Cargo.toml с целью astrae-web-game"
        );
        cmd.arg("--manifest-path")
            .arg(dir.join("Cargo.toml"))
            .args(["--features", "web"]);
    } else {
        cmd.args(["-p", "astrae-web"]);
    }
    let status = cmd.status()?;
    ensure!(
        status.success(),
        "Ошибка компиляции {bin}. Проверьте rustup target add {TARGET} и поддержку Web в проекте."
    );
    let wasm = target
        .join(TARGET)
        .join("release")
        .join(format!("{bin}.wasm"));
    let status = Command::new(tool)
        .args([
            "--target",
            "web",
            "--no-typescript",
            "--out-name",
            "player",
            "--out-dir",
        ])
        .arg(out)
        .arg(&wasm)
        .status()?;
    ensure!(
        status.success(),
        "Ошибка wasm-bindgen при обработке {}",
        wasm.display()
    );
    Ok(())
}

fn validate_output(output: &Path) -> Result<()> {
    if !output.exists() {
        return Ok(());
    }
    ensure!(
        output.symlink_metadata()?.is_dir(),
        "Некорректный каталог сборки"
    );
    let previous = output.join("game.json");
    if output.read_dir()?.next().is_some() {
        ensure!(
            previous.symlink_metadata().is_ok_and(|file| file.is_file()),
            "Выберите пустую папку для веб-сборки"
        );
        let v: serde_json::Value = serde_json::from_slice(
            &fs::read(previous).context("Выберите пустую папку для веб-сборки")?,
        )?;
        ensure!(
            v["generator"] == "astrae-web-v1",
            "Папка занята другой сборкой"
        );
    }
    Ok(())
}

fn publish(staging: &Path, output: &Path) -> Result<()> {
    validate_output(output)?;
    if !output.exists() {
        fs::rename(staging, output)?;
        return Ok(());
    }
    // Never recursively remove a destination, including a user-specified --out.
    // Publish the entry point last. Content-addressed data shared with the previous build stays valid.
    let mut paths = fs::read_dir(staging)?.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|e| match e.file_name().to_str() {
        Some("index.html") => 2,
        Some("game.json") => 1,
        _ => 0,
    });
    for entry in &paths {
        let dest = output.join(entry.file_name());
        ensure!(
            entry.file_type()?.is_file()
                && (!dest.try_exists()? || dest.symlink_metadata()?.is_file()),
            "Недопустимый путь {}",
            dest.display()
        );
    }
    for entry in paths {
        fs::rename(entry.path(), output.join(entry.file_name()))?;
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let mut dir = None;
    let mut output = None;
    let mut scene = None;
    let mut serve = None;
    let mut port = 8080;
    let mut args = env::args_os().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("Нет значения для {}", flag.to_string_lossy()))
        };
        match flag.to_str() {
            Some("--project") => dir = Some(PathBuf::from(value()?)),
            Some("--out") => output = Some(PathBuf::from(value()?)),
            Some("--scene") => scene = Some(value()?.to_string_lossy().replace('\\', "/")),
            Some("--serve") => serve = Some(PathBuf::from(value()?)),
            Some("--port") => port = value()?.to_string_lossy().parse()?,
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            _ => bail!("{HELP}"),
        }
    }
    if let Some(folder) = serve {
        let server = astrae_web::server::Server::start(&folder, port)?;
        println!("{}", server.url());
        loop {
            std::thread::park();
        }
    }
    let dir = dir.context(HELP)?.canonicalize()?;
    let manifest = dir.join(MANIFEST);
    let project: Project = serde_json::from_slice(
        &fs::read(&manifest).with_context(|| format!("Не найден {}", manifest.display()))?,
    )
    .with_context(|| format!("Проверьте {}", manifest.display()))?;
    ensure!(
        project.version == 1 && files::is_portable_asset_path(&project.asset_root),
        "Проверьте версию и путь к ресурсам в project.astraengine"
    );
    ensure!(
        project
            .game
            .as_ref()
            .is_none_or(|s| astrae_assets::project::valid_game_id(s)),
        "Некорректный идентификатор игры"
    );
    let root = dir.join(&project.asset_root).canonicalize()?;
    ensure!(
        root.starts_with(&dir) && root != dir && root.is_dir(),
        "Папка ресурсов должна находиться в проекте"
    );
    let window = project.settings.window;
    window.validate()?;
    let menu = scene.is_none() && project.settings.play_from_menu.unwrap_or(true);
    let startup = startup(&project, &root, scene)?;
    let output = output.unwrap_or_else(|| dir.join("dist/web"));
    let output = env::current_dir()?.join(output);
    let parent = output.parent().context("Нет папки назначения")?;
    fs::create_dir_all(parent)?;
    let parent = parent.canonicalize()?;
    ensure!(
        !parent.starts_with(&root),
        "Сборку нельзя записывать внутрь ресурсов"
    );
    let output = parent.join(output.file_name().context("Нет имени папки сборки")?);
    ensure!(
        output != root && !root.starts_with(&output),
        "Сборка не должна пересекаться с ресурсами"
    );
    validate_output(&output)?;
    let files = pack::collect(&dir, &root, &startup)?;
    let temp = tempfile::Builder::new()
        .prefix(".astrae-web-")
        .tempdir_in(&parent)?;
    let staging = temp.path().join("web");
    fs::create_dir(&staging)?;
    eprintln!("Astrae Web · {TARGET}");
    compile(&dir, project.game.is_some(), &staging)?;
    eprintln!("Astrae Web · Упаковка ресурсов");
    let data = pack::build(&root, files, &staging)?;
    let info = serde_json::json!({
        "generator":"astrae-web-v1","title":project.title,"width":window.width,"height":window.height,
        "scene":startup,"menu":menu,"game":project.game,"data":data,
    });
    fs::write(staging.join("game.json"), serde_json::to_vec(&info)?)?;
    for (name, source) in [
        ("index.html", include_str!("../shell/index.html")),
        ("app.js", include_str!("../shell/app.js")),
        ("worker.js", include_str!("../shell/worker.js")),
        ("audio.js", include_str!("../shell/audio.js")),
    ] {
        fs::write(staging.join(name), source)?;
    }
    if project.game.is_some() {
        fs::write(
            staging.join("NeDO-LICENSE.txt"),
            include_bytes!("../../physics/src/nedo/LICENSE"),
        )?;
        fs::write(
            staging.join("NeDO-NOTICE.txt"),
            include_bytes!("../../physics/src/nedo/NOTICE"),
        )?;
    }
    publish(&staging, &output)?;
    println!("Веб-сборка готова · {}", output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuild_replaces_only_package_files_and_refuses_an_unrelated_directory() -> Result<()> {
        let t = tempfile::tempdir()?;
        let output = t.path().join("output");
        let unrelated = t.path().join("other");
        fs::create_dir(&unrelated)?;
        fs::write(unrelated.join("index.html"), "original")?;
        for version in ["first", "second"] {
            let staging = t.path().join(version);
            fs::create_dir(&staging)?;
            fs::write(
                staging.join("game.json"),
                r#"{"generator":"astrae-web-v1"}"#,
            )?;
            fs::write(staging.join("index.html"), version)?;
            assert!(publish(&staging, &unrelated).is_err());
            publish(&staging, &output)?;
            assert_eq!(fs::read_to_string(output.join("index.html"))?, version);
            if version == "first" {
                fs::write(output.join("notes.txt"), "keep")?;
            }
        }
        assert_eq!(fs::read_to_string(output.join("notes.txt"))?, "keep");
        assert_eq!(
            fs::read_to_string(unrelated.join("index.html"))?,
            "original"
        );
        Ok(())
    }
}
