use anyhow::{Result, ensure};
use std::{
    path::Path,
    process::{Command, Stdio},
};

pub(crate) fn reveal(path: &Path) -> Result<()> {
    ensure!(
        path.is_dir() || path.is_file(),
        "Ресурс {} недоступен",
        path.display()
    );
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/open");
    #[cfg(windows)]
    let mut command = Command::new("explorer.exe");
    #[cfg(not(any(target_os = "macos", windows)))]
    let mut command = Command::new("xdg-open");
    #[cfg(windows)]
    {
        if path.is_file() {
            command.arg("/select,");
        }
        // Explorer does not understand canonical Windows verbatim paths.
        let name = path.to_string_lossy();
        if let Some(share) = name.strip_prefix(r"\\?\UNC\") {
            command.arg(format!(r"\\{share}"));
        } else {
            command.arg(name.strip_prefix(r"\\?\").unwrap_or(&name));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if path.is_file() {
            command.arg("-R");
        }
        command.arg(path);
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    command.arg(if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    });
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
