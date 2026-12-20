//! Bounded event-loop mailbox. Idle sessions do not need a timer or repaint.
use super::jobs::{Jobs, Wake};
use super::*;
use astrae_editor_ipc::{self as ipc, Delivery, Event};
use std::{collections::VecDeque, sync::mpsc, time::Instant};

#[cfg(test)]
#[path = "../../../../ai-tests/editor/checks/mcp_queue.rs"]
mod tests;

type Publish = Box<dyn FnOnce(&mut Workspace) -> Result<Reply> + Send>;
struct Pending {
    id: String,
    write: bool,
    deadline: Instant,
    publish: Publish,
}
impl Pending {
    fn apply(self, work: &mut Workspace, task: &jobs::Task, busy: bool) -> Reply {
        if task.cancelled() {
            return jobs::cancelled();
        }
        if Instant::now() >= self.deadline {
            return Reply::failed("timeout", "Истёк срок применения запроса");
        }
        if self.write && busy {
            return Reply::failed("busy", "Редактор занят вводом");
        }
        (self.publish)(work).unwrap_or_else(failure)
    }
}

pub(crate) struct Bridge {
    _listener: Option<ipc::Listener>,
    private: Option<mpsc::Receiver<worker::Mail>>,
    session: api::Session,
    visible: bool,
    rx: mpsc::Receiver<Delivery>,
    queue: VecDeque<Pending>,
    prepared_tx: mpsc::Sender<Pending>,
    prepared_rx: mpsc::Receiver<Pending>,
    wake: Wake,
    jobs: Jobs,
    pub tests: testing::Tests,
}

impl Bridge {
    pub fn start(work: &Workspace, wake: Wake, config: Option<worker::Config>) -> Result<Self> {
        let ed = &work.editor;
        let project = ed.manifest_path.parent().context("Нет папки проекта")?;
        let session = ipc::new_session(project, &ed.root)?;
        let (tx, rx) = mpsc::sync_channel::<Delivery>(32);
        let (prepared_tx, prepared_rx) = mpsc::channel();
        let notify = wake.clone();
        let private = if config.is_some() {
            Some(worker::listen(wake.clone())?)
        } else {
            None
        };
        let listener = if private.is_none() {
            Some(ipc::Listener::start(session.clone(), move |delivery| {
                if let Err(err) = tx.try_send(delivery) {
                    let (mpsc::TrySendError::Full(call) | mpsc::TrySendError::Disconnected(call)) =
                        err;
                    call.respond(Reply::failed("busy", "Очередь запросов заполнена"));
                } else {
                    notify()
                }
            })?)
        } else {
            None
        };
        let tests = Tests::new(wake.clone(), config);
        Ok(Self {
            _listener: listener,
            private,
            session,
            visible: true,
            rx,
            prepared_tx,
            prepared_rx,
            queue: VecDeque::new(),
            jobs: Jobs::new(wake.clone()),
            wake,
            tests,
        })
    }

    fn prepare<T: Send + 'static>(
        &self,
        id: &str,
        write: bool,
        compute: impl FnOnce(&jobs::Task) -> Result<T> + Send + 'static,
        publish: impl FnOnce(T, &mut Workspace) -> Result<Reply> + Send + 'static,
    ) -> Result<Reply> {
        let tx = self.prepared_tx.clone();
        self.jobs.task(id).run(move |task| {
            let prepared = compute(task)?;
            task.check()?;
            let publish = Box::new(move |work: &mut Workspace| publish(prepared, work));
            tx.send(Pending {
                id: task.id.clone(),
                write,
                deadline: Instant::now() + std::time::Duration::from_secs(5),
                publish,
            })
            .map_err(|_| reject("closed", "Редактор закрыт"))?;
            Ok(Reply::pending(
                Status::Running,
                &task.id,
                "checking_versions",
            ))
        })
    }
    fn command(
        &mut self,
        work: &mut Workspace,
        ctx: &egui::Context,
        request: &api::Request,
        deadline: Instant,
    ) -> Result<Reply> {
        let cmd = &request.command;
        let id = request.request_id.as_deref();
        if cmd.access() == api::Access::Job {
            return Ok(self.jobs.query(
                id.context("Нужен request_id")?,
                matches!(cmd, Command::JobCancel(_)),
            ));
        }
        let generated;
        // The parent already assigned a ticket to background reads. Keep it
        // through the child queue so job_status and cancellation address that task.
        let id = if cmd.access() == api::Access::Write || (self.private.is_some() && id.is_some()) {
            Some(id.context("Нужен request_id")?)
        } else if matches!(
            cmd,
            Command::AssetList(_) | Command::AssetRefs(_) | Command::DialogueValidate(_)
        ) || cmd.test_id().is_some()
        {
            generated = uuid::Uuid::new_v4().simple().to_string();
            Some(generated.as_str())
        } else {
            None
        };
        if let Some(id) = id
            && let Some(reply) = self.jobs.begin(id, cmd)?
        {
            return Ok(reply);
        }
        let result = (|| -> Result<Reply> {
            let occupied = busy(work, ctx) || self.tests.input_active();
            if cmd.test_id().is_some() || matches!(cmd, Command::TestStart(_)) {
                return self.tests.call(
                    work,
                    ctx,
                    request,
                    id.map(|i| self.jobs.task(i)),
                    occupied,
                    self.visible,
                );
            }
            if cmd.access() == api::Access::Write && occupied {
                return Err(reject("busy", "Завершите жест или ввод перед командой"));
            }
            if let Command::DialogueValidate(a) = cmd {
                return narrative::check_graph(&work.editor, a, self.jobs.task(id.unwrap()));
            }
            if let Command::AssetList(a) = cmd {
                let a = a.clone();
                let root = work.editor.root.clone();
                return self
                    .jobs
                    .task(id.unwrap())
                    .run(move |task| assets::list(&root, &a, task));
            }
            if let Command::CharacterEdit(a) = cmd {
                let change = narrative::CharacterChange::new(&work.editor, a)?;
                if change.needs_scan() {
                    return self.prepare(
                        id.unwrap(),
                        true,
                        move |task| {
                            let stamp = change.check(task)?;
                            Ok((change, stamp))
                        },
                        |(change, stamp), work| change.publish(&mut work.editor, Some(stamp)),
                    );
                }
                let result = change.publish(&mut work.editor, None)?;
                ctx.request_repaint();
                return Ok(result);
            }
            if let Command::SceneEdit(a) = cmd {
                let batch = scene::Batch::new(&mut work.editor, a)?;
                if batch.heavy(a) {
                    let edit = a.clone();
                    return self.prepare(
                        id.unwrap(),
                        true,
                        move |task| {
                            let staged = batch.prepare(&edit, Some(task))?;
                            Ok((staged, edit))
                        },
                        |(batch, edit), work| batch.publish(&mut work.editor, &edit),
                    );
                }
                let result = batch.prepare(a, None)?.publish(&mut work.editor, a)?;
                ctx.request_repaint();
                return Ok(result);
            }
            if let Some(scan) = assets::Scan::from_editor(&work.editor, cmd)? {
                let command = cmd.clone();
                return self.prepare(
                    id.unwrap(),
                    cmd.access() == api::Access::Write,
                    move |task| scan.analyze(task),
                    move |prepared, work| prepared.publish(&mut work.editor, &command),
                );
            }
            if matches!(
                cmd,
                Command::AssetRestore(_) | Command::AssetCreate(_) | Command::TabSave(_)
            ) {
                let id = id.unwrap();
                let command = cmd.clone();
                self.queue.push_back(Pending {
                    id: id.into(),
                    write: true,
                    deadline,
                    publish: Box::new(move |work| dispatch(work, &command, false)),
                });
                (self.wake)();
                return Ok(Reply::pending(Status::Accepted, id, "queued"));
            }
            let mut reply = dispatch(work, cmd, occupied)?;
            if matches!(cmd, Command::EditorState(_)) {
                reply.data["tests"] = self.tests.state()
            }
            if cmd.access() == api::Access::Write {
                ctx.request_repaint()
            }
            Ok(reply)
        })()
        .unwrap_or_else(failure);
        if let Some(id) = id {
            self.jobs.update(id, result.clone());
            Ok(result.with_id(id))
        } else {
            Ok(result)
        }
    }

    pub fn drain(&mut self, work: &mut Workspace, ctx: &egui::Context, visible: bool) {
        self.visible = visible;
        self.jobs.drain();
        if let Some(rx) = &self.private {
            match rx.try_recv() {
                Ok(worker::Mail::Command(message, out)) => {
                    let request = api::Request {
                        command: message.command,
                        client_id: "worker".into(),
                        session: self.session.clone(),
                        request_id: message.request_id,
                    };
                    let reply = if request.command.test_id().is_some()
                        || matches!(
                            request.command,
                            Command::TestStart(_) | Command::JobStatus(_) | Command::JobCancel(_)
                        ) {
                        self.command(
                            work,
                            ctx,
                            &request,
                            Instant::now() + std::time::Duration::from_secs(5),
                        )
                        .unwrap_or_else(failure)
                    } else {
                        Reply::failed("wrong_context", "Рабочая команда недоступна в копии")
                    };
                    let _ = out.send(reply);
                }
                Ok(worker::Mail::Closed) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.tests.disconnect(work, ctx, "worker");
                    work.editor.exit = true
                }
                _ => {}
            }
            return;
        }
        self.queue.extend(self.prepared_rx.try_iter());
        let ready = self.queue.len();
        for i in 0..8 {
            let Ok(call) = self.rx.try_recv() else { break };
            if call.expired() {
                continue;
            }
            let result = match &call.event {
                Event::Call(req) => self
                    .command(work, ctx, req, call.deadline)
                    .unwrap_or_else(failure),
                Event::Disconnect(client) => {
                    self.tests.disconnect(work, ctx, client);
                    Reply::ok(json!({}))
                }
            };
            call.respond(result);
            if i == 7 {
                (self.wake)()
            }
        }
        if ready > 0
            && let Some(p) = self.queue.pop_front()
        {
            let task = self.jobs.task(&p.id);
            let write = p.write;
            let occupied = busy(work, ctx) || self.tests.input_active();
            let result = p.apply(work, &task, occupied);
            self.jobs.update(&task.id, result);
            if write {
                ctx.request_repaint()
            }
            if !self.queue.is_empty() {
                (self.wake)()
            }
        }
    }
}
