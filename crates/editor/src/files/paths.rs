//! Shared validation for local operations and the editor protocol.
use anyhow::{Result, ensure};
use astrae_assets::files as kinds;
use std::{
    fs,
    path::{Path, PathBuf},
};
pub fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

// Apply the same portable name rules before asking Windows to resolve a DOS
// device name, including when it is followed by an ordinary extension.
fn reserved_name(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    if matches!(
        stem.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) {
        return true;
    }
    stem.strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"))
        .is_some_and(|suffix| {
            let mut chars = suffix.chars();
            matches!(chars.next(), Some('1'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
        })
}

/// Validate the real ancestors as well as the text. Even a missing destination
/// must have an existing project parent, without symlinks or junctions.
pub fn checked(root: &Path, raw: &str) -> Result<PathBuf> {
    let portable = raw.replace('\\', "/");
    let path = PathBuf::from(&portable);
    ensure!(
        kinds::is_portable_asset_path(&portable)
            && kinds::relevant(&path)
            && !portable
                .chars()
                .any(|c| c.is_control() || "<>\"|?*".contains(c))
            && !portable
                .split('/')
                .any(|p| p.ends_with([' ', '.']) || p.len() > 255 || reserved_name(p)),
        "Ожидался относительный путь ресурса"
    );
    let base = root.canonicalize()?;
    let mut part = base.clone();
    for c in path.components() {
        part.push(c);
        match part.symlink_metadata() {
            Ok(m) => ensure!(
                !is_link(&m) && part.canonicalize()?.starts_with(&base),
                "Ссылка выходит за границы проекта"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && part == base.join(&path) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}
