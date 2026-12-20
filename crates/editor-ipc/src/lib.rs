//! Local, per-instance editor transport. Only used by the editor and the MCP bridge.

use anyhow::{Context, Result, ensure};
use astrae_editor_protocol::{MAX_REPLY, MAX_REQUEST, Reply, Request, Session, VERSION};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    runtime::{Builder, Runtime},
    sync::{Semaphore, oneshot},
    time::timeout,
};
use uuid::Uuid;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as local;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as local;

const WAIT: Duration = Duration::from_secs(5);

fn registry() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(unix)]
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")));
    let path = base
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("No user runtime directory"))?
        .join("Astrae")
        .join("mcp-v1");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&path)?;
    if !path.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Invalid session directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata()?.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other("Session directory must be private"));
        }
    }
    Ok(path)
}

pub fn new_session(project: &Path, root: &Path) -> Result<Session> {
    let project = project.canonicalize()?;
    let asset_root = root.canonicalize()?;
    ensure!(
        asset_root != project && asset_root.starts_with(&project),
        "Asset root outside project"
    );
    Ok(Session {
        session_id: Uuid::new_v4().simple().to_string(),
        version: VERSION,
        project,
        asset_root,
        pid: std::process::id(),
    })
}

fn runtime() -> io::Result<Runtime> {
    Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}

#[derive(Serialize, Deserialize)]
enum Message {
    Ping(Session),
    Call(Box<Request>),
    Watch(Session, String),
}

async fn send(io: &mut (impl AsyncWrite + Unpin), data: &[u8]) -> io::Result<()> {
    io.write_u32(data.len() as u32).await?;
    io.write_all(data).await?;
    io.flush().await
}
async fn receive(io: &mut (impl AsyncRead + Unpin), limit: usize) -> Result<Vec<u8>> {
    let size = io.read_u32().await? as usize;
    ensure!(size <= limit, "Message too large");
    let mut buf = vec![0; size];
    io.read_exact(&mut buf).await?;
    Ok(buf)
}

pub enum Event {
    Call(Box<Request>),
    Disconnect(String),
}

/// The editor owns a delivery from enqueue until a short reply or job ticket is ready.
pub struct Delivery {
    pub event: Event,
    pub deadline: Instant,
    response: oneshot::Sender<Reply>,
}
impl Delivery {
    pub fn expired(&self) -> bool {
        matches!(self.event, Event::Call(_))
            && (self.response.is_closed() || Instant::now() >= self.deadline)
    }
    pub fn respond(self, reply: Reply) {
        let _ = self.response.send(reply);
    }
}

type Dispatch = Arc<dyn Fn(Delivery) + Send + Sync>;
async fn handle(
    mut stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    session: Session,
    dispatch: Dispatch,
    watchers: Arc<Semaphore>,
) -> Result<()> {
    let bytes = receive(&mut stream, MAX_REQUEST).await?;
    let msg: Message = serde_json::from_slice(&bytes)?;
    let matching = match &msg {
        Message::Call(r) => r.session == session,
        Message::Ping(s) | Message::Watch(s, _) => s == &session,
    };
    let reply = if !matching {
        Reply::failed("wrong_session", "Editor instance or project changed")
    } else if matches!(msg, Message::Ping(_)) {
        Reply::ok(serde_json::to_value(session)?)
    } else if let Message::Watch(_, id) = msg {
        // Keep a descriptor open for each client that owns tests. EOF also
        // fires on an abrupt process exit. There is no timer or heartbeat.
        ensure!(astrae_editor_protocol::valid_id(&id), "Invalid client");
        let permit = watchers
            .try_acquire_owned()
            .context("Too many test clients")?;
        send(
            &mut stream,
            &serde_json::to_vec(&Reply::ok(serde_json::to_value(&session)?))?,
        )
        .await?;
        tokio::spawn(async move {
            let _permit = permit;
            let _ = stream.read_u8().await;
            let (response, _) = oneshot::channel();
            dispatch(Delivery {
                event: Event::Disconnect(id),
                deadline: Instant::now() + WAIT,
                response,
            });
        });
        return Ok(());
    } else {
        let event = match msg {
            Message::Call(r) => Event::Call(r),
            _ => unreachable!(),
        };
        let (response, rx) = oneshot::channel();
        dispatch(Delivery {
            event,
            deadline: Instant::now() + WAIT,
            response,
        });
        match timeout(WAIT, rx).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Reply::failed("closed", "Editor closed"),
            Err(_) => Reply::failed("timeout", "Check job_status before retrying a write"),
        }
    };
    let mut bytes = serde_json::to_vec(&reply)?;
    if bytes.len() > MAX_REPLY {
        bytes = serde_json::to_vec(&Reply::failed("too_large", "Request a smaller result"))?;
    }
    send(&mut stream, &bytes).await?;
    let _ = timeout(Duration::from_secs(1), stream.read_u8()).await;
    Ok(())
}

pub struct Listener {
    path: PathBuf,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Listener {
    pub fn start(
        session: Session,
        dispatch: impl Fn(Delivery) + Send + Sync + 'static,
    ) -> Result<Self> {
        let dispatch: Dispatch = Arc::new(dispatch);
        let path = registry()?.join(format!("{}.json", session.session_id));
        let rt = runtime()?;
        let mut socket = {
            let _guard = rt.enter();
            local::Listener::bind(&session.session_id)?
        };
        let (stop, mut rx) = oneshot::channel();
        let bytes = serde_json::to_vec(&session)?;
        let thread = thread::Builder::new()
            .name("editor-ipc".into())
            .spawn(move || {
                rt.block_on(async move {
                    let permits = Arc::new(Semaphore::new(16));
                    let watchers = Arc::new(Semaphore::new(32));
                    loop {
                        let conn =
                            tokio::select! { _=&mut rx=>break, stream=socket.accept()=>stream };
                        let Ok(conn) = conn else { break };
                        let Ok(permit) = permits.clone().try_acquire_owned() else {
                            continue;
                        };
                        let job = handle(conn, session.clone(), dispatch.clone(), watchers.clone());
                        tokio::spawn(async move {
                            let _permit = permit;
                            let _ = timeout(WAIT + Duration::from_secs(5), job).await;
                        });
                    }
                })
            })?;
        let this = Self {
            path,
            stop: Some(stop),
            thread: Some(thread),
        };
        use std::io::Write;
        fs::File::create_new(&this.path)?.write_all(&bytes)?;
        Ok(this)
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct Client {
    rt: Runtime,
    project: PathBuf,
    id: String,
    connected: Vec<(Session, Box<dyn AsyncWrite + Send + Unpin>)>,
}
impl Client {
    pub fn new(project: &Path) -> Result<Self> {
        let mut project = project.canonicalize().context("Editor project not found")?;
        if project.is_file() {
            ensure!(
                project
                    .file_name()
                    .is_some_and(|f| f == "project.astraengine"),
                "Expected a project folder or project.astraengine"
            );
            project.pop();
        }
        Ok(Self {
            rt: runtime()?,
            project,
            id: Uuid::new_v4().simple().to_string(),
            connected: vec![],
        })
    }
    fn lookup(&self, id: &str) -> Result<Session> {
        ensure!(
            id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid session ID"
        );
        let path = registry()?.join(format!("{id}.json"));
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && meta.len() < 65536,
            "Invalid session record"
        );
        let s: Session = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            s.version == VERSION
                && s.session_id == id
                && s.project == self.project
                && s.asset_root.starts_with(&self.project),
            "Session, protocol or project mismatch"
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(self.project.join("project.astraengine"))?)?;
        let asset_root = manifest["asset_root"]
            .as_str()
            .context("Project has no asset root")?;
        ensure!(
            self.project.join(asset_root).canonicalize()? == s.asset_root,
            "Asset root changed"
        );
        Ok(s)
    }
    fn exchange(&self, id: &str, msg: Message, limit: Duration) -> Result<Reply> {
        let data = serde_json::to_vec(&msg)?;
        ensure!(data.len() <= MAX_REQUEST, "Request exceeds 1 MiB");
        self.rt.block_on(async {
            timeout(limit, async {
                let mut conn = local::connect(id).await?;
                send(&mut conn, &data).await?;
                let received = receive(&mut conn, MAX_REPLY).await?;
                let _ = conn.write_u8(1).await;
                Ok(serde_json::from_slice(&received)?)
            })
            .await
            .context("Editor request timed out")?
        })
    }
    fn watch(&mut self, session: &Session) -> Result<()> {
        if self.connected.iter().any(|(s, _)| s == session) {
            return Ok(());
        }
        let hello = serde_json::to_vec(&Message::Watch(session.clone(), self.id.clone()))?;
        let connection = self.rt.block_on(async {
            timeout(WAIT, async {
                let mut stream = local::connect(&session.session_id).await?;
                send(&mut stream, &hello).await?;
                let reply: Reply = serde_json::from_slice(&receive(&mut stream, MAX_REPLY).await?)?;
                ensure!(
                    reply.data == serde_json::to_value(session)?,
                    "Wrong test owner session"
                );
                Ok::<_, anyhow::Error>(stream)
            })
            .await
            .context("Test connection timed out")?
        })?;
        self.connected.push((session.clone(), Box::new(connection)));
        Ok(())
    }
    pub fn sessions(&self) -> Result<Vec<Session>> {
        let mut sessions = vec![];
        for entry in fs::read_dir(registry()?)?.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            if let Ok(s) = self.lookup(id)
                && let Ok(reply) =
                    self.exchange(id, Message::Ping(s.clone()), Duration::from_millis(500))
                && reply.data == serde_json::to_value(&s)?
            {
                sessions.push(s);
            }
        }
        sessions.sort_by_key(|s| s.pid);
        Ok(sessions)
    }
    pub fn call(
        &mut self,
        id: &str,
        request_id: Option<String>,
        command: astrae_editor_protocol::Command,
    ) -> Reply {
        let s = match self.lookup(id) {
            Ok(s) => s,
            Err(e) => return Reply::failed("wrong_session", e),
        };
        if matches!(command, astrae_editor_protocol::Command::TestStart(_))
            && let Err(e) = self.watch(&s)
        {
            return Reply::failed("disconnected", format!("Cannot watch test session: {e:#}"));
        }
        let msg = Message::Call(Box::new(Request {
            session: s,
            client_id: self.id.clone(),
            request_id,
            command,
        }));
        self.exchange(id, msg, WAIT + Duration::from_secs(6))
            .unwrap_or_else(|e| {
                Reply::failed(
                    "disconnected",
                    format!("{e:#}. Check job_status before retrying."),
                )
            })
    }
}
