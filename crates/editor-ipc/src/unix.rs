use std::{io, path::PathBuf};
use tokio::net::{UnixListener, UnixStream};

fn path(id: &str) -> io::Result<PathBuf> {
    Ok(super::registry()?.join(format!("{id}.sock")))
}
pub struct Listener {
    path: PathBuf,
    inner: UnixListener,
}
impl Listener {
    pub fn bind(id: &str) -> io::Result<Self> {
        let path = path(id)?;
        Ok(Self {
            inner: UnixListener::bind(&path)?,
            path,
        })
    }
    pub async fn accept(&mut self) -> io::Result<UnixStream> {
        self.inner.accept().await.map(|a| a.0)
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
pub async fn connect(id: &str) -> io::Result<UnixStream> {
    UnixStream::connect(path(id)?).await
}
