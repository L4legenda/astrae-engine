//! Private child protocol. No registry entry, recent project, OS input, or visible window.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command as Process, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Config {
    pub project: PathBuf,
    pub document: PathBuf,
    pub dir: PathBuf,
    pub test_id: String,
    pub size: [u32; 2],
    pub scale: f32,
    pub details: Value,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Message {
    pub command: Command,
    pub request_id: Option<String>,
}
pub(crate) enum Mail {
    Command(Message, mpsc::Sender<Reply>),
    Closed,
}

fn write_message(out: &mut impl Write, message: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *out, message)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

pub(crate) fn run() -> Result<()> {
    let input = io::stdin();
    let mut line = String::new();
    input
        .lock()
        .take((api::MAX_REPLY + 1) as u64)
        .read_line(&mut line)?;
    let config: Config = serde_json::from_str(&line)?;
    let expected = run_root()?.join(&config.test_id);
    ensure!(
        uuid::Uuid::parse_str(&config.test_id).is_ok()
            && config.dir.canonicalize()? == expected.canonicalize()?
            && config.project.canonicalize()?.parent()
                == Some(config.dir.canonicalize()?.as_path())
            && config
                .project
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with("copy-")),
        "Неверное расположение тестовой копии"
    );
    let work = match crate::project_manager::Project::open(&config.project)
        .and_then(|p| Workspace::open(&p, None, Some(config.document.clone())))
    {
        Ok(work) => work,
        Err(e) => {
            // The parent has already sent a TestStart after the configuration.
            // Respond on that same private pipe even if the renderer never starts.
            line.clear();
            input
                .lock()
                .take((api::MAX_REQUEST + 1) as u64)
                .read_line(&mut line)?;
            let mut reply = Reply::failed(
                "dependency_unavailable",
                format!("{}: {e:#}", config.document.display()),
            );
            reply.data = json!({"test_id":config.test_id,"directory":config.dir,"path":rel(&config.document),"source":"saved"});
            return write_message(&mut io::stdout().lock(), &reply);
        }
    };
    crate::app::run(
        crate::app::Mode::Workspace(Box::new(work)),
        None,
        Some(config.scale),
        None,
        true,
        Some(config),
    )
}

fn read_message<T: serde::de::DeserializeOwned>(input: &mut impl BufRead, max: usize) -> Result<T> {
    let mut line = Vec::new();
    let size = input.take((max + 1) as u64).read_until(b'\n', &mut line)?;
    ensure!(
        size > 0 && size <= max && line.last() == Some(&b'\n'),
        "Неполный ответ фонового редактора"
    );
    Ok(serde_json::from_slice(&line)?)
}

pub(crate) fn listen(wake: jobs::Wake) -> Result<mpsc::Receiver<Mail>> {
    let (tx, rx) = mpsc::sync_channel(2);
    thread::Builder::new()
        .name("test-input".into())
        .spawn(move || {
            let mut input = io::stdin().lock();
            let mut out = io::stdout().lock();
            while let Ok(request) = read_message(&mut input, api::MAX_REQUEST) {
                let (send, receive) = mpsc::channel();
                if tx.send(Mail::Command(request, send)).is_err() {
                    break;
                }
                wake();
                let Ok(reply) = receive.recv() else { break };
                if write_message(&mut out, &reply).is_err() {
                    break;
                }
            }
            let _ = tx.send(Mail::Closed);
            wake();
        })?;
    Ok(rx)
}

pub struct Forward {
    pub command: Command,
    pub task: jobs::Task,
}
pub struct Saved {
    pub id: String,
    pub client: String,
    tx: Option<mpsc::SyncSender<Forward>>,
    thread: Option<thread::JoinHandle<()>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    initial: jobs::Task,
}

struct ChildPipe {
    child: Child,
    writer: Option<ChildStdin>,
    replies: mpsc::Receiver<Reply>,
}
impl ChildPipe {
    fn start(config: &Config) -> Result<Self> {
        let temp = config.project.join(".worker");
        fs::create_dir(&temp)?;
        let mut process = Process::new(std::env::current_exe()?);
        process
            .arg("--mcp-worker")
            .current_dir(&config.project)
            // Override both the live library and auto-discovery next to a
            // developer build. A saved run only sees its own project files.
            .env("ASTRAE_MUSIC_ROOT", config.project.join("Music/RustStudio"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(config.dir.join("worker.log"))?);
        for env in [
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
            "TMP",
            "TEMP",
            "TMPDIR",
        ] {
            process.env(env, &temp);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            process.creation_flags(0x08000000);
        }
        let mut child = process.spawn()?;
        let writer = child.stdin.take();
        let output = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::sync_channel(1);
        let mut this = Self {
            child,
            writer,
            replies,
        };
        thread::Builder::new()
            .name("test-output".into())
            .spawn(move || {
                let mut output = BufReader::new(output);
                while let Ok(reply) = read_message(&mut output, api::MAX_REPLY) {
                    if tx.send(reply).is_err() {
                        break;
                    }
                }
            })?;
        write_message(this.writer.as_mut().unwrap(), config)?;
        Ok(this)
    }
    fn exchange(&mut self, cmd: Command, id: Option<String>) -> Result<Reply> {
        write_message(
            self.writer.as_mut().unwrap(),
            &Message {
                command: cmd,
                request_id: id,
            },
        )?;
        self.replies
            .recv_timeout(Duration::from_secs(35))
            .context("Нет ответа от фонового редактора")
    }
    fn execute(
        &mut self,
        cmd: Command,
        task: &jobs::Task,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<Reply> {
        let id = task.id.clone();
        let mut reply = self.exchange(cmd, Some(id.clone()))?;
        let until = Instant::now() + Duration::from_secs(90);
        let mut sent = false;
        let mut progress = Value::Null;
        while reply.status.pending() {
            if Instant::now() >= until {
                return Err(reject("timeout", "Фоновая проверка не завершилась вовремя"));
            }
            if reply.data != progress {
                progress = reply.data.clone();
                task.finish(Reply {
                    status: Status::Running,
                    ..reply
                });
            }
            let next =
                if (task.cancelled() || stop.load(std::sync::atomic::Ordering::Acquire)) && !sent {
                    sent = true;
                    Command::JobCancel(api::JobCancel {})
                } else {
                    thread::sleep(Duration::from_millis(16));
                    Command::JobStatus(api::JobStatus {})
                };
            reply = self.exchange(next, Some(id.clone()))?;
        }
        Ok(reply)
    }
}
impl Drop for ChildPipe {
    fn drop(&mut self) {
        self.writer.take();
        for _ in 0..40 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Saved {
    pub fn start(
        source: snapshot::Source,
        opts: &api::TestStart,
        request: &api::Request,
        task: jobs::Task,
    ) -> Result<Self> {
        let size = [opts.width.unwrap_or(1440), opts.height.unwrap_or(880)];
        let scale = opts.scale.unwrap_or(1.);
        ensure!(
            (0.5..=3.).contains(&scale)
                && size.iter().all(|v| (320..=4096).contains(v))
                && u64::from(size[0]) * u64::from(size[1]) <= 8_388_608,
            "Недопустимый размер или масштаб"
        );
        ensure!(
            size[0] as f32 / scale >= 740. && size[1] as f32 / scale >= 510.,
            "Минимум 740 × 510 логических точек"
        );
        let (tx, rx) = mpsc::sync_channel::<Forward>(8);
        let id = uuid::Uuid::new_v4().simple().to_string();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut actor = Self {
            id: id.clone(),
            client: request.client_id.clone(),
            tx: Some(tx),
            thread: None,
            stop: stop.clone(),
            initial: task.clone(),
        };
        let session_id = request.session.session_id.clone();
        let opts = opts.clone();
        actor.thread = Some(thread::Builder::new().name("saved-project".into()).spawn(
            move || {
                let dir = match make_run(&id, &source.manifest) {
                    Ok(dir) => dir,
                    Err(e) => {
                        task.finish(failure(e));
                        return;
                    }
                };
                let mut origin = json!({
                    "source":"saved", "mode":"saved", "test_id":id, "session_id":session_id,
                    "start_request_id":task.id, "directory":dir, "path":rel(&source.document),
                    "requested_unix_ms":unix_ms(), "excluded_drafts":source.skipped,
                });
                let snapshot = match source.copy(&dir, &task) {
                    Ok(snapshot) => snapshot,
                    Err(e) => {
                        let reply = if task.cancelled() {
                            jobs::cancelled()
                        } else {
                            failure(e)
                        };
                        task.finish(report(&dir, &origin, reply));
                        return;
                    }
                };
                origin
                    .as_object_mut()
                    .unwrap()
                    .extend(snapshot.details.as_object().unwrap().clone());
                let copy = snapshot.project;
                let launch = || -> Result<_> {
                    task.check()?;
                    let cfg = Config {
                        dir: dir.clone(),
                        project: copy.path().to_owned(),
                        document: source.document,
                        test_id: id.clone(),
                        size,
                        scale,
                        details: origin.clone(),
                    };
                    task.stage("starting_renderer");
                    let mut pipe = ChildPipe::start(&cfg)?;
                    let r = pipe.execute(Command::TestStart(opts), &task, &stop)?;
                    Ok((pipe, r))
                };
                let (mut worker, reply) = match launch() {
                    Ok(result) => result,
                    Err(e) => {
                        let reply = if task.cancelled() {
                            jobs::cancelled()
                        } else {
                            failure(e)
                        };
                        task.finish(cleanup(copy, &origin, reply));
                        return;
                    }
                };
                if reply.status != Status::Succeeded {
                    drop(worker);
                    task.finish(cleanup(copy, &origin, reply));
                    return;
                }
                task.finish(reply);
                let mut last = Instant::now();
                let mut ending = None;
                while !stop.load(std::sync::atomic::Ordering::Acquire) {
                    let f = match rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(f) => f,
                        Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() < IDLE => {
                            if !matches!(worker.child.try_wait(), Ok(None)) {
                                break;
                            }
                            continue;
                        }
                        _ => break,
                    };
                    last = Instant::now();
                    if f.task.cancelled() {
                        f.task.finish(jobs::cancelled());
                        continue;
                    }
                    let end = matches!(f.command, Command::TestEnd(_));
                    match worker.execute(f.command, &f.task, &stop) {
                        Ok(r) if end => {
                            ending = Some((f.task, r));
                            break;
                        }
                        Ok(r) => f.task.finish(r),
                        Err(e) => {
                            f.task.finish(failure(e));
                            break;
                        }
                    }
                }
                let (owner, reply) = if let Some((task, reply)) = ending {
                    (Some(task), reply)
                } else {
                    let mut reply = worker
                        .exchange(
                            Command::TestEnd(api::TestEnd {
                                test_id: id.clone(),
                            }),
                            Some(uuid::Uuid::new_v4().simple().to_string()),
                        )
                        .unwrap_or_else(failure);
                    reply.data["reason"] =
                        json!(if stop.load(std::sync::atomic::Ordering::Acquire) {
                            "disconnect"
                        } else {
                            "expired"
                        });
                    reply.data["interrupted"] = json!(true);
                    reply.data["status"] = json!(Status::Cancelled);
                    (None, reply)
                };
                drop(worker);
                let reply = cleanup(copy, &origin, reply);
                if let Some(task) = owner {
                    task.finish(reply)
                }
                for f in rx.try_iter() {
                    f.task
                        .finish(Reply::failed("test_closed", "Проверка завершена"))
                }
            },
        )?);
        Ok(actor)
    }
    pub fn shutdown(&self) {
        self.initial.cancel();
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
    pub fn send(&self, command: &Command, task: jobs::Task) -> Result<Reply> {
        let accepted = Reply::pending(Status::Accepted, &task.id, "background");
        self.tx
            .as_ref()
            .context("Тест завершён")?
            .try_send(Forward {
                command: command.clone(),
                task,
            })
            .map_err(|_| reject("busy", "Фоновый редактор недоступен или очередь заполнена"))?;
        Ok(accepted)
    }
}
fn cleanup(copy: tempfile::TempDir, origin: &Value, mut reply: Reply) -> Reply {
    let dir = copy.path().parent().unwrap().to_owned();
    let path = copy.path().to_owned();
    if let Err(err) = copy.close() {
        reply.status = Status::Partial;
        reply.error = Some(api::Problem {
            code: "cleanup_failed".into(),
            message: err.to_string(),
        });
        reply.data["remaining_copy"] = json!(path);
        reply.data["copy_removed"] = json!(false);
    } else {
        reply.data["copy_removed"] = json!(true);
    }
    report(&dir, origin, reply)
}

fn remaining_copy(dir: &Path) -> io::Result<Option<PathBuf>> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with("copy-") {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

/// Preserve the source and final status even when copying or opening the document
/// failed before the worker could produce a frame.
fn report(dir: &Path, origin: &Value, mut reply: Reply) -> Reply {
    if !reply.data.is_object() {
        reply.data = json!({"result":reply.data});
    }
    if let Some(data) = reply.data.as_object_mut() {
        for (key, value) in origin.as_object().unwrap() {
            data.insert(key.clone(), value.clone());
        }
        data.entry("ended_unix_ms")
            .or_insert_with(|| json!(unix_ms()));
        if !data.contains_key("copy_removed") {
            // A failed copy_once has dropped its TempDir. Confirm removal on disk.
            match remaining_copy(dir) {
                Ok(None) => {
                    data.insert("copy_removed".into(), json!(true));
                }
                outcome => {
                    match outcome {
                        Ok(path) => data.insert("remaining_copy".into(), json!(path)),
                        Err(e) => data.insert("cleanup_error".into(), json!(e.to_string())),
                    };
                    data.insert("copy_removed".into(), json!(false));
                    reply.status = Status::Partial;
                }
            }
        }
        if reply.status != Status::Succeeded {
            data.entry("reason").or_insert_with(|| {
                json!(if reply.status == Status::Cancelled {
                    "cancelled"
                } else {
                    "failed"
                })
            });
            data.insert("interrupted".into(), json!(true));
        }
        data.entry("status").or_insert_with(|| json!(reply.status));
        if reply.status == Status::Partial {
            data.insert("status".into(), json!(Status::Partial));
        }
    }
    // Only write the supervisor's own report location, never a child-supplied path.
    let report = dir.join("report.json");
    reply.data["report"] = json!(report);
    if let Some(err) = &reply.error {
        reply.data["error"] = json!(err)
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&reply.data)
        && let Err(e) = crate::files::atomic_write(&report, &bytes)
    {
        reply.status = Status::Partial;
        reply.error = Some(api::Problem {
            code: "report_failed".into(),
            message: e.to_string(),
        });
    }
    reply
}

impl Drop for Saved {
    fn drop(&mut self) {
        self.initial.cancel();
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
