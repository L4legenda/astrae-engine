//! "cargo astrae" builds the player and editor. Arguments forward a regular Cargo action.

use std::{env, ffi::OsStr, process::Command};

fn main() -> std::io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    match args.first().and_then(|arg| arg.to_str()) {
        None if args.is_empty() => {
            cargo.args([
                "build",
                "--release",
                "--locked",
                "-p",
                "astrae",
                "-p",
                "astrae-editor",
            ]);
        }
        Some("web") => {
            cargo
                .args(["run", "--release", "--locked", "-p", "astrae-web", "--"])
                .args(&args[1..]);
        }
        Some("build" | "check" | "test" | "clippy" | "run") => {
            cargo.args(&args);
        }
        _ => {
            eprintln!("cargo astrae [build|check|test|clippy|run] [Cargo arguments...]");
            eprintln!("cargo astrae web --project DIR [--out DIR] [--scene FILE]");
            eprintln!("With no arguments, builds the release editor and player.");
            if matches!(args[0].to_str(), Some("--help" | "-h")) {
                return Ok(());
            }
            std::process::exit(2);
        }
    }
    let status = cargo.status()?;
    if !args.iter().any(|arg| {
        [
            OsStr::new("--help"),
            OsStr::new("-h"),
            OsStr::new("--dry-run"),
        ]
        .contains(&arg.as_os_str())
    }) {
        match astrae_build::maintain() {
            Ok(count) if count > 0 => {
                eprintln!("Astrae removed {count} build cache entries.");
            }
            Err(error) => eprintln!("Astrae skipped build cache maintenance: {error}"),
            _ => {}
        }
    }
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}
