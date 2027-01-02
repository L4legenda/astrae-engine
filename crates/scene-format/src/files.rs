//! Same-directory atomic replacement and optimistic revisions. OS locks serialize
//! cooperating writers; revision checks also catch external edits before commit.
//! A non-cooperating writer can still race the final check/rename on some OSes.
use crate::content_digest;
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revision {
    Missing,
    Content([u8; 32]),
}
impl Revision {
    pub fn of(bytes: &[u8]) -> Self {
        Self::Content(content_digest(bytes))
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        let file = match astrae_io::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::Missing),
            Err(error) => return Err(error),
        };
        // Layered animation files can exceed the scene reader's allocation
        // limit. A version check needs only a streaming digest.
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Expected a regular file"));
        }
        let mut hash = blake3::Hasher::new();
        hash.update_reader(file)?;
        Ok(Self::Content(*hash.finalize().as_bytes()))
    }
}

pub fn read_limited(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let file = astrae_io::File::open(path)?;
    if file.metadata()?.len() > limit as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Scene document exceeds its size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Scene document exceeds its size limit",
        ));
    }
    Ok(bytes)
}

struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn acquire_lock(path: &Path, parent: &Path) -> io::Result<fs::File> {
    let locks = parent.join(".astrae-engine/scene-locks");
    fs::create_dir_all(&locks)?;
    let lock_name = blake3::hash(
        path.file_name()
            .ok_or_else(|| io::Error::other("Missing scene filename"))?
            .to_string_lossy()
            .as_bytes(),
    )
    .to_hex();
    // Keep the lock inode permanently: deleting it can split a queued lock into
    // two independent locks. A process crash releases the OS lock automatically.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(locks.join(format!("{lock_name}.lock")))?;
    lock.try_lock().map_err(io::Error::from)?;
    Ok(lock)
}

fn staged_write(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
    verify: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let parent = parent_of(path);
    let stage = Staged(parent.join(format!(".scene-{}.tmp", uuid::Uuid::new_v4())));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stage.0)?;
    write(&mut file)?;
    if let Ok(metadata) = fs::metadata(path) {
        if metadata.permissions().readonly() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The scene file is read-only",
            ));
        }
        file.set_permissions(metadata.permissions())?;
    }
    file.sync_all()?;
    drop(file);
    verify()?;
    fs::rename(&stage.0, path)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

/// Atomically replace a file, rejecting a concurrent edit when its revision
/// differs from `expected`.
pub fn atomic_write(path: &Path, bytes: &[u8], expected: Revision) -> io::Result<Revision> {
    let parent = parent_of(path);
    fs::create_dir_all(parent)?;
    let _lock = acquire_lock(path, parent)?;
    let changed = || io::Error::other("Scene changed on disk; reload before saving");
    if Revision::read(path)? != expected {
        return Err(changed());
    }
    staged_write(
        path,
        |file| file.write_all(bytes),
        || {
            if Revision::read(path)? != expected {
                return Err(changed());
            }
            Ok(())
        },
    )?;
    Ok(Revision::of(bytes))
}

/// Atomically replace a file without a revision precondition. Used for editor
/// metadata and auxiliary files that keep their own consistency rules.
pub fn atomic_replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_replace_with(path, |file| file.write_all(bytes))
}

/// Stream a derived file into a temporary sibling. Publish it only after the
/// producer has succeeded and the file has been flushed to disk.
pub fn atomic_replace_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    fs::create_dir_all(parent_of(path))?;
    staged_write(path, write, || Ok(()))
}

/// Atomically create a new file, failing if the destination already exists.
pub fn atomic_create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = parent_of(path);
    fs::create_dir_all(parent)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}
