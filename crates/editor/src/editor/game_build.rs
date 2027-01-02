//! Explicit game build, including the player used by F5 and F6.
use super::*;
use std::process::{Command, Stdio};

const SCRIPT: &str = if cfg!(windows) {
    "Build.bat"
} else {
    "Build.command"
};

use std::io::{BufReader, Read};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebOpen {
    Play,
    Stats,
    Folder,
}

pub(super) struct GameBuild {
    task: images::Task<String>,
    percent: Arc<AtomicU8>,
    started: Instant,
    web: bool,
}

fn cargo_percent(line: &str) -> Option<u8> {
    let line = line.trim_start();
    if line.starts_with("Finished `") {
        return Some(99);
    }
    let (_, counts) = line.strip_prefix("Building [")?.split_once(']')?;
    let (done, total) = counts
        .split_whitespace()
        .next()?
        .trim_end_matches(':')
        .split_once('/')?;
    let done = done.parse::<u32>().ok()?;
    let total = total.parse::<u32>().ok()?;
    (total > 0 && done <= total).then(|| ((100 * u64::from(done) / u64::from(total)).min(99)) as u8)
}

const WEB: &str = "dist/web";

#[derive(Default)]
enum WebProgress {
    #[default]
    Exporter,
    Player,
    Resources,
}

impl WebProgress {
    fn update(&mut self, line: &str) -> Option<u8> {
        if line.starts_with("Astrae Web · wasm32-") {
            *self = Self::Player;
            return Some(15);
        }
        if line.starts_with("Astrae Web · Упаковка") {
            *self = Self::Resources;
            return Some(80);
        }
        if let Some((done, total)) = line.strip_prefix("Astrae assets ")?.split_once('/') {
            let done = done.parse::<u32>().ok()?;
            let total = total.parse::<u32>().ok()?;
            return (total > 0 && done <= total)
                .then(|| 80 + (19 * u64::from(done) / u64::from(total)) as u8);
        }
        None
    }

    fn cargo(&self, n: u8) -> u8 {
        match self {
            Self::Exporter => (u16::from(n) * 15 / 100) as u8,
            Self::Player => 15 + (u16::from(n) * 65 / 100) as u8,
            Self::Resources => 80,
        }
    }
}

fn compile_web(dir: &Path, percent: &AtomicU8) -> Result<String> {
    let player = crate::launch::default_player()?;
    let engine = player
        .ancestors()
        .nth(3)
        .filter(|p| p.join("crates/build/Cargo.toml").is_file())
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap()
        });
    ensure!(
        engine.join(".cargo/config.toml").is_file(),
        "Для веб-сборки нужны исходники Astrae"
    );
    let mut command = Command::new("cargo");
    command
        .args(["astrae", "web", "--project"])
        .arg(dir.canonicalize()?);
    run_build(command, engine, WEB, percent)?;
    ensure!(
        dir.join(WEB).join("index.html").is_file(),
        "Сборка не создала index.html"
    );
    Ok(format!("Веб-версия собрана · 100% · {WEB}"))
}

fn compile(dir: &Path, percent: &AtomicU8) -> Result<String> {
    let (command, destination) = if dir.join(SCRIPT).is_file() {
        #[cfg(windows)]
        let mut cmd = Command::new("cmd.exe");
        #[cfg(windows)]
        cmd.args(["/D", "/C", ".\\Build.bat"]);
        #[cfg(not(windows))]
        let mut cmd = Command::new("/bin/bash");
        #[cfg(not(windows))]
        cmd.arg("./Build.command");
        (cmd, "dist")
    } else {
        ensure!(
            dir.join("Cargo.toml").is_file(),
            "В проекте нет {SCRIPT} или Cargo.toml"
        );
        let mut cmd = Command::new("cargo");
        cmd.args([
            "build",
            "--release",
            "--locked",
            "--bins",
            "--target-dir",
            "target",
        ]);
        (cmd, "target/release")
    };
    run_build(command, dir, destination, percent)
}

fn build_player(dir: &Path, player: &Path, id: &str, percent: &AtomicU8) -> Result<()> {
    ensure!(
        astrae_assets::project::valid_game_id(id),
        "Некорректный идентификатор игры"
    );
    let profile = player.parent().context("Нет папки плеера")?;
    let target = profile.parent().context("Нет каталога сборки")?;
    let release = profile.ends_with("release");
    ensure!(
        release || profile.ends_with("debug"),
        "Для сборки игрового плеера нужен каталог target/release или target/debug"
    );
    let mut command = Command::new("cargo");
    let engine = target.parent().filter(|p| {
        p.join("crates/build/Cargo.toml").is_file() && p.join(".cargo/config.toml").is_file()
    });
    if engine.is_some() {
        command.arg("astrae");
    }
    command
        .args(["build", "--locked", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(target)
        .arg("--bin")
        .arg(format!("astrae-game-{id}"));
    if release {
        command.arg("--release");
    }
    run_build(command, engine.unwrap_or(dir), "target", percent)?;
    Ok(())
}

fn run_build(
    mut command: Command,
    dir: &Path,
    destination: &str,
    percent: &AtomicU8,
) -> Result<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    // Both streams share a pipe. Cargo redraws progress using carriage returns.
    let (reader, writer) = std::io::pipe()?;
    let mut child = command
        .current_dir(dir)
        .env("CARGO_TERM_PROGRESS_WHEN", "always")
        .env("CARGO_TERM_PROGRESS_WIDTH", "100")
        .env("CARGO_TERM_COLOR", "never")
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()
        .context("Не удалось запустить сборку игры")?;
    drop(command);
    let mut web = (destination == WEB).then(WebProgress::default);
    let mut tail = VecDeque::new();
    let mut bytes = Vec::new();
    let mut input = BufReader::new(reader).bytes();
    let read = loop {
        let next = input.next();
        match next {
            Some(Err(e)) => break Err(e),
            Some(Ok(b'\r' | b'\n')) | None => {}
            Some(Ok(byte)) => {
                if bytes.len() < 8192 {
                    bytes.push(byte);
                }
                continue;
            }
        }
        let line = String::from_utf8_lossy(&bytes);
        let progress = web
            .as_mut()
            .and_then(|phase| phase.update(&line))
            .or_else(|| {
                cargo_percent(&line).map(|n| web.as_ref().map_or(n, |phase| phase.cargo(n)))
            });
        if let Some(n) = progress {
            percent.fetch_max(n, Ordering::Relaxed);
        } else if !line.trim().is_empty() {
            if tail.len() == 24 {
                tail.pop_front();
            }
            tail.push_back(line.into_owned());
        }
        bytes.clear();
        if next.is_none() {
            break Ok(());
        }
    };
    drop(input);
    let status = child.wait()?;
    read?;
    if !status.success() {
        anyhow::bail!(
            "Ошибка сборки игры ({status})\n{}",
            tail.make_contiguous().join("\n")
        );
    }
    Ok(if dir.join(destination).is_dir() {
        format!("Игра собрана · 100% · {destination}")
    } else {
        "Игра собрана · 100%".into()
    })
}

impl Editor {
    pub(crate) fn building_game(&self) -> bool {
        self.game_build.is_some()
    }

    pub(crate) fn game_progress(&self) -> Option<String> {
        let build = self.game_build.as_ref()?;
        let seconds = build.started.elapsed().as_secs();
        let percent = build.percent.load(Ordering::Relaxed);
        let target = if build.web {
            "для браузера"
        } else {
            "игры"
        };
        Some(format!(
            "Сборка {target}… {percent}% · {}:{:02}",
            seconds / 60,
            seconds % 60
        ))
    }

    pub(crate) fn build_game(&mut self) -> Result<()> {
        self.build_target(false)
    }

    pub(crate) fn build_web(&mut self) -> Result<()> {
        self.build_target(true)
    }

    pub(crate) fn web_directory(&self) -> PathBuf {
        self.manifest_path.with_file_name("dist").join("web")
    }

    pub(crate) fn open_web(&mut self, mode: WebOpen) -> Result<()> {
        if crate::mcp::inspect::synthetic() {
            crate::mcp::inspect::block("Открытие веб-сборки доступно только из редактора");
            anyhow::bail!("Открытие веб-сборки доступно только из редактора");
        }
        ensure!(!self.building_game(), "Дождитесь завершения сборки");
        let folder_path = self.web_directory();
        ensure!(
            folder_path.join("index.html").is_file(),
            "Сначала соберите игру для браузера"
        );
        if mode == WebOpen::Folder {
            return crate::project_manager::reveal_folder(&folder_path);
        }
        if self.web_preview.is_none() {
            self.web_preview = Some(astrae_web::server::Server::preview(&folder_path)?);
        }
        let mut url = self.web_preview.as_ref().unwrap().url();
        if mode == WebOpen::Stats {
            url.push_str("?stats=1");
        }
        #[cfg(windows)]
        let mut command = {
            let mut command = Command::new("rundll32.exe");
            command.arg("url.dll,FileProtocolHandler");
            command
        };
        #[cfg(target_os = "macos")]
        let mut command = Command::new("/usr/bin/open");
        #[cfg(not(any(target_os = "macos", windows)))]
        let mut command = Command::new("xdg-open");
        let mut child = command
            .arg(&url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Откройте {url} в браузере"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        self.status = format!("Веб-версия · {url}");
        Ok(())
    }

    fn build_target(&mut self, web: bool) -> Result<()> {
        if crate::mcp::inspect::synthetic() {
            crate::mcp::inspect::block("Сборка доступна только из редактора");
            anyhow::bail!("Сборка доступна только из редактора");
        }
        ensure!(!self.playing(), "Остановите игру перед сборкой");
        ensure!(!self.building_game(), "Сборка уже выполняется");
        let dir = self
            .manifest_path
            .parent()
            .context("Нет папки проекта")?
            .to_owned();
        let root = self.root.clone();
        ensure!(
            !self.images.tabs.iter().any(|t| t.saving() || t.dirty()),
            "Сохраните изображения перед сборкой"
        );
        ensure!(
            !self.tabs.iter().any(|tab| tab.dirty())
                && !self.stories.tabs.iter().any(|tab| tab.dirty()),
            "Сохраните изменённые сцены и диалоги перед сборкой"
        );
        let game = Manifest::read(&self.manifest_path)?.game;
        let percent = Arc::new(AtomicU8::new(0));
        let progress = percent.clone();
        let task = images::Task::spawn(self.images.wake.as_ref(), move || {
            if web {
                // The exporter cooks the image archives into the web package.
                drop(transfer::Lock::idle(&root)?);
                return compile_web(&dir, &progress);
            }
            {
                let _lock = transfer::Lock::idle(&root)?;
                astrae_assets::images::cook_assets(&root)?;
            }
            let package = dir.join(SCRIPT).is_file();
            if let Some(id) = game.filter(|_| dir.join("Cargo.toml").is_file()) {
                build_player(&dir, &crate::launch::default_player()?, &id, &progress)?;
                if !package {
                    return Ok("Игровой плеер собран · 100%".into());
                }
            }
            compile(&dir, &progress)
        });
        self.game_build = Some(GameBuild {
            task,
            percent,
            started: Instant::now(),
            web,
        });
        self.status = if web {
            "Сборка для браузера…"
        } else {
            "Сборка игры…"
        }
        .into();
        Ok(())
    }

    pub(super) fn poll_game_build(&mut self) {
        if let Some(result) = self.game_build.as_ref().and_then(|build| build.task.poll()) {
            self.game_build = None;
            match result {
                Ok(status) => self.status = status,
                Err(error) => {
                    self.status = "Ошибка сборки игры".into();
                    self.dialog = Some(Dialog::BuildError(format!("{error:#}")));
                }
            }
        }
    }
}

#[test]
fn web_build_reports_player_and_packaging_separately() {
    let mut phase = WebProgress::default();
    assert!(phase.cargo(99) < 15);
    assert_eq!(
        phase.update("Astrae Web · wasm32-unknown-unknown"),
        Some(15)
    );
    assert_eq!(phase.cargo(50), 47);
    assert_eq!(phase.update("Astrae Web · Упаковка ресурсов"), Some(80));
    assert_eq!(phase.update("Astrae assets 0/0"), None);
    assert_eq!(phase.update("Astrae assets 5/4"), None);
    assert_eq!(phase.update("Astrae assets 401/401"), Some(99));
}

#[test]
fn game_build_parses_real_cargo_counters() {
    assert_eq!(
        cargo_percent("    Building [====>  ] 12/13: astrae-build(bin)  "),
        Some(92)
    );
    assert_eq!(cargo_percent("Building [==] 1/1"), Some(99));
    assert_eq!(cargo_percent("Building [ ] 0/0"), None);
    assert_eq!(cargo_percent("warning 1/2"), None);
}

#[cfg(test)]
#[test]
fn explicit_build_updates_the_game_player_and_reports_compile_errors() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let player = dir.join("target/release/astrae");
    let percent = AtomicU8::new(0);
    fs::write(
        dir.join("Cargo.toml"),
        r#"[package]
name = "preview-test"
version = "0.1.0"
edition = "2024"
[[bin]]
name = "astrae-game-example"
path = "main.rs"
[workspace]
"#,
    )
    .unwrap();
    fs::write(
        dir.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"preview-test\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let source = dir.join("main.rs");
    for text in ["first", "updated"] {
        fs::write(&source, format!("fn main() {{println!(\"{text}\");}}")).unwrap();
        build_player(dir, &player, "example", &percent).unwrap();
        let binary = astrae_assets::project::game_player(&player, "example").unwrap();
        let output = Command::new(binary).output().unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), text);
    }
    fs::write(source, "compile_error!(\"broken game\"); fn main() {}").unwrap();
    assert!(build_player(dir, &player, "example", &percent).is_err());
}
