//! Loopback preview for the flat export directory. No project source tree is served.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub struct Server {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Port zero asks the OS for a free port.
    pub fn start(dir: &Path, port: u16) -> Result<Self> {
        Self::bind(dir, Some(port))
    }

    /// Keep the same origin between editor sessions so browser preferences
    /// persist. Fall back to a free port for a second copy of the project.
    pub fn preview(dir: &Path) -> Result<Self> {
        Self::bind(dir, None)
    }

    fn bind(dir: &Path, port: Option<u16>) -> Result<Self> {
        let root = dir
            .canonicalize()
            .context("Сначала соберите игру для браузера")?;
        ensure!(
            manifest(&root)?.generator == "astrae-web-v1" && root.join("index.html").is_file(),
            "Не найдена веб-сборка Astrae"
        );
        let bind = |port| TcpListener::bind(("127.0.0.1", port));
        let socket = match port {
            Some(port) => bind(port),
            None => {
                let hash = blake3::hash(root.as_os_str().as_encoded_bytes());
                let bytes = hash.as_bytes();
                let port = 20_000 + u16::from_le_bytes([bytes[0], bytes[1]]) % 15_000;
                bind(port).or_else(|_| bind(0))
            }
        }
        .context("Не удалось открыть локальный порт")?;
        let address = socket.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        let thread = thread::Builder::new()
            .name("astrae-preview".into())
            .spawn(move || {
                for connection in socket.incoming() {
                    if signal.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = connection else { continue };
                    // Only a few requests can be in flight. A slow download must not block the shell.
                    let root = root.clone();
                    if Arc::strong_count(&signal) > 17 {
                        continue;
                    }
                    let keep = signal.clone();
                    let _ =
                        thread::Builder::new()
                            .name("astrae-web-file".into())
                            .spawn(move || {
                                let _ = serve(stream, &root);
                                drop(keep);
                            });
                }
            })?;
        Ok(Self {
            address,
            stop,
            thread: Some(thread),
        })
    }

    pub fn url(&self) -> String {
        format!("http://{}/", self.address)
    }
}

#[derive(Deserialize)]
struct Manifest {
    generator: String,
    data: Data,
}
#[derive(Deserialize)]
struct Data {
    chunks: Vec<Chunk>,
    audio: BTreeMap<String, String>,
}
#[derive(Deserialize)]
struct Chunk {
    name: String,
}

fn manifest(root: &Path) -> io::Result<Manifest> {
    let file = root.join("game.json");
    if !file.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(serde_json::from_slice(&fs::read(file)?)?)
}

// A rebuild can exclude previously shipped files. Keep the preview in sync
// with game.json without restarting the server or deleting prior artifacts.
fn current_asset(root: &Path, name: &str) -> bool {
    manifest(root).is_ok_and(|m| {
        m.data.chunks.iter().any(|chunk| chunk.name == name)
            || m.data.audio.values().any(|sound| sound == name)
    })
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if TcpStream::connect_timeout(&self.address, Duration::from_millis(200)).is_ok()
            && let Some(t) = self.thread.take()
        {
            let _ = t.join();
        }
    }
}

fn file_type(name: &str) -> Option<&'static str> {
    match name {
        "index.html" => Some("text/html; charset=utf-8"),
        "app.js" | "worker.js" | "player.js" | "audio.js" => Some("text/javascript; charset=utf-8"),
        "game.json" => Some("application/json"),
        "player_bg.wasm" => Some("application/wasm"),
        "NeDO-LICENSE.txt" | "NeDO-NOTICE.txt" => Some("text/plain; charset=utf-8"),
        _ => {
            let (part, ext) = name.split_once('.')?;
            let (prefix, hash) = part.split_once('-')?;
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            match (prefix, ext) {
                ("assets", "bin") => Some("application/octet-stream"),
                ("sound", "wav") => Some("audio/wav"),
                ("sound", "ogg") => Some("audio/ogg"),
                ("sound", "mp3") => Some("audio/mpeg"),
                ("sound", "flac") => Some("audio/flac"),
                _ => None,
            }
        }
    }
}

fn serve(mut socket: TcpStream, root: &Path) -> io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut input = BufReader::new((&socket).take(16384));
    let mut line = String::new();
    input.read_line(&mut line)?;
    let mut request = line.split_whitespace();
    let head = match request.next() {
        Some("GET") => false,
        Some("HEAD") => true,
        _ => {
            return socket
                .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n");
        }
    };
    let path = request
        .next()
        .unwrap_or_default()
        .split('?')
        .next()
        .unwrap_or_default();
    let name = if path == "/" {
        "index.html"
    } else {
        path.strip_prefix('/').unwrap_or_default()
    };
    let mut header = String::new();
    loop {
        header.clear();
        if input.read_line(&mut header)? == 0 {
            return Ok(());
        }
        if header.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("Host")
            && !matches!(
                value.trim().split(':').next(),
                Some("127.0.0.1" | "localhost")
            )
        {
            return socket.write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
        }
    }
    let path = root.join(name);
    let hashed = name.starts_with("assets-") || name.starts_with("sound-");
    let Some(mime) = file_type(name).filter(|_| {
        path.symlink_metadata().is_ok_and(|m| m.is_file()) && (!hashed || current_asset(root, name))
    }) else {
        return socket.write_all(
            b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        );
    };
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let cache = if hashed {
        "public, max-age=31536000, immutable"
    } else {
        "no-store"
    };
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nCross-Origin-Resource-Policy: same-origin\r\n\r\n"
    )?;
    if !head {
        io::copy(&mut file, &mut socket)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const EMPTY: &str = r#"{"generator":"astrae-web-v1","data":{"chunks":[],"audio":{}}}"#;

    #[test]
    fn preview_reuses_the_project_origin_and_tolerates_a_busy_port() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("game.json"), EMPTY)?;
        fs::write(dir.path().join("index.html"), "preview")?;
        let first = Server::preview(dir.path())?;
        let url = first.url();
        let second = Server::preview(dir.path())?;
        assert_ne!(second.url(), url);
        drop(first);
        assert_eq!(Server::preview(dir.path())?.url(), url);
        Ok(())
    }

    #[test]
    fn serves_only_web_package_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::write(root.join("game.json"), EMPTY)?;
        fs::write(root.join("index.html"), "preview")?;
        fs::write(root.join("player_bg.wasm"), "binary")?;
        fs::write(root.join("private.json"), "secret")?;
        let server = Server::start(root, 0)?;
        let get = |path: &str| -> io::Result<String> {
            let mut stream = TcpStream::connect(server.address)?;
            write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")?;
            let mut data = String::new();
            stream.read_to_string(&mut data)?;
            Ok(data)
        };
        assert!(get("/?stats=1")?.ends_with("preview"));
        assert!(get("/player_bg.wasm")?.contains("application/wasm"));
        let name = format!("assets-{}.bin", "0".repeat(64));
        fs::write(root.join(&name), "asset")?;
        assert!(get(&format!("/{name}"))?.contains("404"));
        let mut updated: serde_json::Value = serde_json::from_str(EMPTY)?;
        updated["data"]["chunks"] = serde_json::json!([{"name": name}]);
        fs::write(root.join("game.json"), serde_json::to_vec(&updated)?)?;
        assert!(get(&format!("/{name}"))?.ends_with("asset"));
        for path in [
            "/../index.html",
            "/private.json",
            "//index.html",
            "/%2e%2e/game.json",
            "/a\\index.html",
        ] {
            assert!(get(path)?.contains("404"), "{path}");
        }
        let address = server.address;
        drop(server);
        assert!(TcpStream::connect(address).is_err());
        Ok(())
    }
}
