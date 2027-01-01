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

pub(super) struct GameBuild {
    task: images::Task<String>,
    percent: Arc<AtomicU8>,
    started: Instant,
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
        if let Some(n) = cargo_percent(&line) {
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
        Some(format!(
            "Сборка игры… {percent}% · {}:{:02}",
            seconds / 60,
            seconds % 60
        ))
    }

    pub(crate) fn build_game(&mut self) -> Result<()> {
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
        });
        self.status = "Сборка игры…".into();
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
