//! A read-only filesystem per browser player. Retain views into downloaded
//! chunks outside linear memory. Copy a file only when a decoder opens it.
use js_sys::Uint8Array;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

thread_local! {
    static FILES: RefCell<HashMap<PathBuf, Option<Uint8Array>>> = RefCell::new(HashMap::new());
}

fn normalize(path: &Path) -> io::Result<PathBuf> {
    let mut out = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::RootDir | Component::CurDir => (),
            Component::ParentDir if out.pop() => (),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    Ok(out)
}

pub fn mount(path: &Path, data: Uint8Array) -> io::Result<()> {
    if !path.starts_with("/assets")
        || !path
            .components()
            .skip(2)
            .all(|c| matches!(c, Component::Normal(_)))
        || path == Path::new("/assets")
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    FILES.with_borrow_mut(|files| {
        for dir in path.ancestors().skip(1) {
            if files.entry(dir.to_owned()).or_default().is_some() {
                return Err(io::ErrorKind::NotADirectory.into());
            }
        }
        if files.contains_key(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        files.insert(path.to_owned(), Some(data));
        Ok(())
    })
}

fn entry(path: &Path) -> io::Result<Option<Uint8Array>> {
    let path = normalize(path)?;
    FILES
        .with_borrow(|files| files.get(&path).cloned())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.display().to_string()))
}

pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    entry(path.as_ref())?;
    normalize(path.as_ref())
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    entry(path.as_ref())?
        .map(|v| v.to_vec())
        .ok_or(io::ErrorKind::IsADirectory.into())
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    Ok(Metadata(entry(path.as_ref())?.map(|v| v.length() as u64)))
}

pub use metadata as symlink_metadata;

#[derive(Clone, Copy)]
pub struct Metadata(Option<u64>);
impl Metadata {
    pub fn is_file(self) -> bool {
        self.0.is_some()
    }
    pub fn is_dir(self) -> bool {
        self.0.is_none()
    }
    pub fn len(self) -> u64 {
        self.0.unwrap_or(0)
    }
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
    pub fn file_type(self) -> Self {
        self
    }
    pub fn is_symlink(self) -> bool {
        false
    }
}

pub struct File(io::Cursor<Vec<u8>>);
impl File {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Ok(Self(io::Cursor::new(read(path)?)))
    }
    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(Metadata(Some(self.0.get_ref().len() as u64)))
    }
}
impl Read for File {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.0.read(bytes)
    }
}
impl Seek for File {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}
