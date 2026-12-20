//! Same-volume session trash used by the file manager.
//!
//! Deleted files stay inside the project until the editor exits, so Ctrl+Z can
//! restore them and a crash cannot silently destroy user data. The trash lives
//! under `.astrae-engine`. On exit each editor cleans only its own slots.
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const STATE: &str = ".astrae-engine";
const TRASH: &str = "trash";

#[derive(Debug)]
pub struct TrashedFile {
    pub original: PathBuf,
    stored: PathBuf,
    paired: bool,
}

impl TrashedFile {
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut paths = vec![self.original.clone()];
        if self.paired {
            paths.push(self.original.with_extension("editdata"));
        }
        paths
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

fn relative_file(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || path
            .components()
            .next()
            .is_some_and(|part| part.as_os_str() == STATE)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Недопустимый путь файла",
        ));
    }
    Ok(())
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(all(windows, test))]
fn directory_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x10 != 0
}

#[cfg(all(not(windows), test))]
fn directory_link(_: &fs::Metadata) -> bool {
    false
}

fn checked_directory(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    if relative.as_os_str().is_empty() {
        return Ok(root.to_owned());
    }
    relative_file(relative)?;
    let path = root.join(relative);
    let metadata = fs::symlink_metadata(&path)?;
    if is_link(&metadata) || !metadata.is_dir() {
        return Err(invalid("Ожидалась папка внутри ассетов проекта"));
    }
    let resolved = path.canonicalize()?;
    if !resolved.starts_with(root) || !resolved.is_dir() {
        return Err(invalid("Папка должна находиться внутри ассетов проекта"));
    }
    Ok(resolved)
}

fn checked_file(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    relative_file(relative)?;
    let path = root.join(relative);
    if is_link(&fs::symlink_metadata(&path)?) {
        return Err(invalid("Ссылки не удаляются"));
    }
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(root) || !canonical.is_file() {
        return Err(invalid("Файл должен находиться внутри ассетов проекта"));
    }
    Ok(canonical)
}

/// Return the direct child `name` of `parent`, creating it when missing.
fn service_directory(parent: &Path, name: &str, root: &Path) -> io::Result<PathBuf> {
    let path = parent.join(name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if is_link(&metadata) || !metadata.is_dir() => {
            return Err(invalid("Недопустимая служебная папка проекта"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&path)?,
        Err(error) => return Err(error),
    }
    let resolved = path.canonicalize()?;
    if resolved.parent() != Some(parent) || !resolved.starts_with(root) {
        return Err(invalid("Служебная папка должна находиться внутри проекта"));
    }
    Ok(resolved)
}

fn trash_directory(root: &Path, create: bool) -> io::Result<PathBuf> {
    let state = if create {
        service_directory(root, STATE, root)?
    } else {
        let state = root.join(STATE);
        let metadata = fs::symlink_metadata(&state)?;
        if is_link(&metadata) || !metadata.is_dir() {
            return Err(invalid("Недопустимая служебная папка проекта"));
        }
        let resolved = state.canonicalize()?;
        if resolved.parent() != Some(root) || !resolved.starts_with(root) {
            return Err(invalid("Служебная папка должна находиться внутри проекта"));
        }
        resolved
    };
    let trash = state.join(TRASH);
    if create {
        service_directory(&state, TRASH, root)
    } else {
        let metadata = fs::symlink_metadata(&trash)?;
        if is_link(&metadata) || !metadata.is_dir() {
            return Err(invalid("Недопустимая папка корзины"));
        }
        let resolved = trash.canonicalize()?;
        if resolved.parent() != Some(state.as_path()) || !resolved.starts_with(root) {
            return Err(invalid("Корзина должна находиться внутри проекта"));
        }
        Ok(resolved)
    }
}

/// Move a file into the session trash. The original path is validated so the
/// operation can never escape the asset root or follow a symlink.
pub fn remove(root: &Path, relative: &Path) -> io::Result<TrashedFile> {
    let root = root.canonicalize()?;
    let source = checked_file(&root, relative)?;
    if super::pair::sidecar(relative) {
        return Err(invalid("Файл правок удаляется вместе с моделью"));
    }
    let paired = super::pair::read(&source)
        .map_err(io::Error::other)?
        .is_some();
    let trash = trash_directory(&root, true)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let slot = (0..1000)
        .find_map(|index| {
            let slot = trash.join(format!("{stamp}-{}-{index}", std::process::id()));
            match fs::create_dir(&slot) {
                Ok(()) => Some(Ok(slot)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
                Err(error) => Some(Err(error)),
            }
        })
        .unwrap_or_else(|| Err(io::Error::other("Не удалось создать запись корзины")))?;

    let stored = slot.join(if paired { "payload.glb" } else { "payload" });
    let result = (|| {
        // Preserve the original path for recovery after an interrupted session.
        fs::write(
            slot.join("original-path.txt"),
            relative.to_string_lossy().as_bytes(),
        )?;
        if paired {
            fs::hard_link(&source, &stored)?;
            fs::hard_link(
                source.with_extension("editdata"),
                stored.with_extension("editdata"),
            )?;
            super::pair::commit(&root, relative, &stored, true).map_err(io::Error::other)?;
        } else {
            fs::rename(&source, &stored)?;
        }
        let stored = stored
            .strip_prefix(&root)
            .map_err(|_| invalid("Корзина должна находиться внутри проекта"))?
            .to_owned();
        Ok(TrashedFile {
            original: relative.into(),
            stored,
            paired,
        })
    })();
    if result.is_err() && !super::pair::pending(&root) {
        let _ = fs::remove_dir_all(&slot);
    }
    result
}

/// Put the last deleted file back. A hard link refuses to replace an existing
/// file atomically on every platform.
pub fn restore(root: &Path, file: &TrashedFile) -> io::Result<()> {
    let root = root.canonicalize()?;
    relative_file(&file.original)?;
    let trash = trash_directory(&root, false)?;
    let stored = root.join(&file.stored);
    if is_link(&fs::symlink_metadata(&stored)?) {
        return Err(invalid("Недопустимая запись корзины"));
    }
    let source = stored.canonicalize()?;
    if !source.starts_with(&trash) || !source.is_file() {
        return Err(invalid("Недопустимая запись корзины"));
    }
    let parent = checked_directory(&root, file.original.parent().unwrap_or(Path::new("")))?;
    let destination = parent.join(
        file.original
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Не указано имя файла"))?,
    );
    if file.paired {
        if super::pair::read(&source)
            .map_err(io::Error::other)?
            .is_none()
        {
            return Err(invalid("Не найден файл правок в корзине"));
        }
        super::pair::commit(&root, &file.original, &source, false).map_err(io::Error::other)?;
    } else {
        if astrae_assets::files::is_glb(&file.original)
            && !super::pair::free(&destination.with_extension("editdata"))
                .map_err(io::Error::other)?
        {
            return Err(invalid("Имя файла правок уже занято"));
        }
        fs::hard_link(&source, &destination)?;
    }
    // A locked trash link must not turn a successful restore into an error.
    let _ = discard(&root, file);
    Ok(())
}

/// A project can have more than one editor and can also contain unclaimed
/// slots after a crash. Never recursively empty a shared trash on exit.
pub fn discard(root: &Path, file: &TrashedFile) -> io::Result<()> {
    let root = root.canonicalize()?;
    let trash = trash_directory(&root, false)?;
    let stored = root.join(&file.stored);
    let slot = stored
        .parent()
        .ok_or_else(|| invalid("Нет папки записи корзины"))?;
    if slot.parent() != Some(trash.as_path())
        || is_link(&fs::symlink_metadata(slot)?)
        || slot.canonicalize()?.parent() != Some(trash.as_path())
    {
        return Err(invalid("Некорректный путь записи корзины"));
    }
    let remove = |path: &Path| match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    };
    remove(&stored)?;
    if file.paired {
        remove(&stored.with_extension("editdata"))?;
    }
    remove(&slot.join("original-path.txt"))?;
    fs::remove_dir(slot)?;
    // Another session may own other slots under this directory.
    let _ = fs::remove_dir(trash);
    Ok(())
}

#[cfg(test)]
fn empty_directory(path: &Path, boundary: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    let resolved = path.canonicalize()?;
    if is_link(&metadata) || !metadata.is_dir() || !resolved.starts_with(boundary) {
        return Err(invalid("Путь выходит за пределы корзины"));
    }
    for entry in fs::read_dir(&resolved)? {
        let path = entry?.path();
        let metadata = fs::symlink_metadata(&path)?;
        if is_link(&metadata) {
            // Unlink junctions/symlinks themselves, never their targets.
            if directory_link(&metadata) {
                fs::remove_dir(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
        } else if metadata.is_dir() {
            empty_directory(&path, boundary)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    fs::remove_dir(&resolved)
}

/// Remove only the dedicated trash directory under this asset root.
#[cfg(test)]
pub fn empty(root: &Path) -> io::Result<()> {
    let root = root.canonicalize()?;
    let trash = match trash_directory(&root, false) {
        Ok(trash) => trash,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    empty_directory(&trash, &trash)
}
