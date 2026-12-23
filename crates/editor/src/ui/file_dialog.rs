//! Native one-file picker. Run from a worker so the event loop stays responsive.
use std::{io, path::PathBuf, process::Command};

pub(super) enum OpenFile {
    Mask,
    Animation,
}

impl OpenFile {
    pub(super) fn choose(self) -> io::Result<Option<PathBuf>> {
        let title = match self {
            Self::Mask => "Выберите изображение маски",
            Self::Animation => "Выберите FBX с анимациями",
        };
        #[cfg(target_os = "windows")]
        let output = {
            use std::os::windows::process::CommandExt;
            let filter = match self {
                Self::Mask => {
                    "Images|*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.tga;*.gif;*.ico|All files|*.*"
                }
                Self::Animation => "FBX|*.fbx",
            };
            Command::new("powershell.exe").creation_flags(0x0800_0000)
                .env("ASTRAE_FILE_TITLE",title).env("ASTRAE_FILE_FILTER",filter)
                .args(["-NoProfile", "-STA", "-Command", concat!(
                    "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
                    "Add-Type -AssemblyName System.Windows.Forms; ",
                    "$dialog = New-Object System.Windows.Forms.OpenFileDialog; ",
                    "$dialog.Title = $env:ASTRAE_FILE_TITLE; $dialog.Filter = $env:ASTRAE_FILE_FILTER; ",
                    "if ($dialog.ShowDialog() -eq 'OK') { [Console]::Write($dialog.FileName) }; $dialog.Dispose()"
                )]).output()?
        };
        #[cfg(target_os = "macos")]
        let output = {
            let filter = match self {
                Self::Mask => "",
                Self::Animation => r#" of type {"fbx", "FBX"}"#,
            };
            Command::new("/usr/bin/osascript").args(["-e",
                &format!("try\nreturn POSIX path of (choose file with prompt \"{title}\"{filter})\non error number -128\nreturn \"\"\nend try")
            ]).output()?
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let output = {
            let mut picker = Command::new("zenity");
            picker.args(["--file-selection", "--title", title]);
            if matches!(self, Self::Animation) {
                picker.arg("--file-filter=FBX | *.[fF][bB][xX]");
            }
            match picker.output() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Command::new("kdialog")
                    .args(["--title", title, "--getopenfilename", "."])
                    .output()?,
                result => result?,
            }
        };
        if !output.status.success() {
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            if output.status.code() == Some(1) {
                return Ok(None);
            }
            return Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ));
        }
        let value = String::from_utf8(output.stdout).map_err(io::Error::other)?;
        let path = value.trim_end_matches(['\r', '\n']);
        Ok((!path.is_empty()).then(|| PathBuf::from(path)))
    }
}
