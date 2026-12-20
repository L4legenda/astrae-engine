//! End-to-end check with the real Cargo process and no network dependencies.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn only_directory(parent: &Path) -> PathBuf {
    let children: Vec<_> = fs::read_dir(parent)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    assert_eq!(children.len(), 1);
    children[0].clone()
}

fn successful(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn changing_output_reuses_cargo_cache_and_a_successful_build_prunes_it() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("game project");
    let home = tmp.path().join("cargo home");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::create_dir_all(project.join(".cargo")).unwrap();
    for file in ["config.toml", "compact.toml"] {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../.cargo")
                .join(file),
            project.join(".cargo").join(file),
        )
        .unwrap();
    }
    fs::write(
        project.join("Cargo.toml"),
        r#"
[package]
name = "probe"
version = "0.1.0"
edition = "2024"
[workspace]
[features]
a = []
b = []
c = []
"#,
    )
    .unwrap();
    fs::write(
        project.join("src/lib.rs"),
        r#"pub const ENABLED: bool = cfg!(feature = "c");"#,
    )
    .unwrap();
    fs::write(
        project.join("src/main.rs"),
        r#"
fn main() { println!("{}", probe::ENABLED); }
"#,
    )
    .unwrap();

    let build = |tool: &str, feature: &str, dest: &str| {
        Command::new(tool)
            .current_dir(&project)
            .env("CARGO_HOME", &home)
            .env("CARGO_TARGET_DIR", project.join(dest))
            .env_remove("CARGO_BUILD_BUILD_DIR")
            .env_remove("CARGO_BUILD_TARGET")
            .env("CARGO_INCREMENTAL", "1")
            .env("ASTRAE_BUILD_CACHE_MIB", "0")
            .args([
                "build",
                "--offline",
                "--features",
                feature,
                "--message-format=json",
            ])
            .output()
            .unwrap()
    };
    for feature in ["a", "b", "c"] {
        successful(build(env!("CARGO"), feature, "target"));
    }
    let prefix = only_directory(&home.join("astrae/build-v1"));
    let profile = only_directory(&prefix).join("debug");
    let incremental = profile.join("incremental");
    let libraries = || {
        let legacy = profile.join(".fingerprint");
        let (dir, marker) = if legacy.is_dir() {
            (legacy, "lib-probe.json")
        } else {
            (profile.join("build/probe"), "fingerprint/lib-probe.json")
        };
        fs::read_dir(dir)
            .unwrap()
            .filter(|d| d.as_ref().unwrap().path().join(marker).is_file())
            .count()
    };
    let variants = || fs::read_dir(&incremental).unwrap().count();
    assert_eq!(variants(), 6);
    assert_eq!(libraries(), 3);
    assert!(!project.join("target/debug/deps").exists());
    assert!(!project.join("target/debug/incremental").exists());
    let tool = env!("CARGO_BIN_EXE_astrae-build");
    assert!(!build(tool, "missing", "qa").status.success());
    assert_eq!(variants(), 6);
    assert_eq!(libraries(), 3);
    let report = successful(build(tool, "c", "qa"));
    assert_eq!(report.matches(r#""fresh":true"#).count(), 2);
    assert_eq!(variants(), 2);
    assert_eq!(libraries(), 2);
    for dest in ["target", "qa"] {
        let executable = project
            .join(dest)
            .join("debug")
            .join(format!("probe{}", std::env::consts::EXE_SUFFIX));
        assert_eq!(
            successful(Command::new(executable).output().unwrap()).trim(),
            "true"
        );
    }
    assert!(successful(build(tool, "c", "target")).contains(r#""fresh":true"#));
    assert_eq!(variants(), 2);
    assert_eq!(libraries(), 2);
}
