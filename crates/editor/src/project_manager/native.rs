use anyhow::{Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(super) fn choose_path(prompt: &str, project_file: bool) -> Result<Option<PathBuf>> {
    #[cfg(target_os = "macos")]
    let output = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            r#"on run argv
try
if (item 2 of argv) is "file" then
    return POSIX path of (choose file with prompt (item 1 of argv) of type {"astraengine"})
else
    return POSIX path of (choose folder with prompt (item 1 of argv))
end if
on error number -128
return ""
end try
end run"#,
            prompt,
            if project_file { "file" } else { "folder" },
        ])
        .output()?;
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .env("ASTRAE_PICKER_PROMPT", prompt)
            .env(
                "ASTRAE_PICK_PROJECT_FILE",
                if project_file { "1" } else { "0" },
            )
            .args([
                "-NoProfile",
                "-STA",
                "-Command",
                r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
if ($env:ASTRAE_PICK_PROJECT_FILE -eq '1') {
    $dialog = New-Object Windows.Forms.OpenFileDialog
    $dialog.Title = $env:ASTRAE_PICKER_PROMPT
    $dialog.Filter = 'Astrae Engine (project.astraengine)|project.astraengine'
    try {
        if ($dialog.ShowDialog() -eq 'OK') { [Console]::Write($dialog.FileName) }
    } finally { $dialog.Dispose() }
} else {
    $dialog = New-Object Windows.Forms.FolderBrowserDialog
    $dialog.Description = $env:ASTRAE_PICKER_PROMPT
    try {
        if ($dialog.ShowDialog() -eq 'OK') { [Console]::Write($dialog.SelectedPath) }
    } finally { $dialog.Dispose() }
}
"#,
            ])
            .output()?
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let output = {
        let mut command = Command::new("zenity");
        command.args(["--file-selection", "--title", prompt]);
        if project_file {
            command.arg("--file-filter=Astrae Engine | project.astraengine");
        } else {
            command.arg("--directory");
        }
        command.output()?
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    ensure!(
        output.status.success(),
        "Выбор пути: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let path = String::from_utf8(output.stdout)?;
    let path = path.trim_end_matches(['\r', '\n']);
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}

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
