use super::*;
use crate::navigation::SceneInput;
use std::sync::mpsc;

pub(super) struct Live {
    pub(super) id: String,
    pub(super) mode: api::TestMode,
    pub(super) dir: PathBuf,
    pub(super) client: String,
    pub(super) frame: inspect::Frame,
    pub(super) wake: jobs::Wake,
    pub(super) tab: u64,
    pub(super) revision: u64,
    pub(super) playback: preview::Playback,
    pub(super) script: Option<script::Script>,
    pub(super) last: Instant,
    pub(super) starting: Option<jobs::Task>,
    pub(super) transition: Option<(jobs::Task, Reply, u64)>,
    pub(super) changed: bool,
    pub(super) metadata: Value,
    pub(super) events: Vec<Value>,
    pub(super) frames: Vec<Value>,
    pub(super) interrupted: Option<String>,
    pub(super) input: SceneInput,
    pub(super) touched: bool,
    pixels: Option<mpsc::Receiver<Result<capture::Encoded>>>,
    failed: Option<Reply>,
}

impl Live {
    pub(super) fn new(
        ed: &Editor,
        request: &api::Request,
        task: jobs::Task,
        wake: jobs::Wake,
        cfg: Option<&worker::Config>,
    ) -> Result<Self> {
        let tab = tabs::active(ed).context("Нет активной вкладки")?;
        if ed
            .stories
            .current()
            .is_some_and(|t| t.graph.preview.is_some())
        {
            return Err(reject(
                "busy",
                "Закройте свой предпросмотр перед запуском теста",
            ));
        }
        let revision = tabs::revision(ed, tab)?;
        let (mode, id, dir, mut metadata) = if let Some(cfg) = cfg {
            (
                api::TestMode::Saved,
                cfg.test_id.clone(),
                cfg.dir.clone(),
                cfg.details.clone(),
            )
        } else {
            let id = uuid::Uuid::new_v4().simple().to_string();
            let dir = make_run(&id, &ed.manifest_path)?;
            (
                api::TestMode::Live,
                id,
                dir,
                json!({"source":"live","path":tabs::summary(ed,tab)?["path"],"session_id":request.session.session_id}),
            )
        };
        metadata["start_request_id"] = json!(task.id);
        metadata["test_id"] = json!(id);
        metadata["mode"] = json!(mode);
        metadata["directory"] = json!(dir);
        metadata["tab_id"] = json!(tab);
        metadata["revision"] = json!(revision);
        metadata["started_unix_ms"] = json!(unix_ms());
        metadata["initial_tabs"] = json!(tabs::snapshot(ed));
        Ok(Self {
            id,
            mode,
            dir,
            client: request.client_id.clone(),
            frame: inspect::Frame::default(),
            wake,
            tab,
            revision,
            playback: preview::Playback::default(),
            script: None,
            last: Instant::now(),
            starting: Some(task),
            changed: false,
            metadata,
            events: vec![],
            frames: vec![],
            interrupted: None,
            input: SceneInput::default(),
            transition: None,
            touched: false,
            pixels: None,
            failed: None,
        })
    }
    pub(super) fn verify(&self, ed: &Editor) -> Result<()> {
        if let Some(reason) = &self.interrupted {
            return Err(reject("interrupted", reason));
        }
        if tabs::active(ed) != Some(self.tab) {
            return Err(reject("wrong_tab", "Активная вкладка изменилась"));
        }
        check(tabs::revision(ed, self.tab)?, self.revision)
    }
    pub(super) fn handle(
        &mut self,
        work: &mut Workspace,
        cmd: &Command,
        task: Option<jobs::Task>,
    ) -> Result<Reply> {
        self.last = Instant::now();
        let ed = &mut work.editor;
        self.verify(ed)?;
        if self.starting.is_some() || self.transition.is_some() {
            return Err(reject("busy", "Дождитесь окончания отрисовки"));
        }
        if self.script.is_some() && !matches!(cmd, Command::UiInspect(_)) {
            return Err(reject("busy", "Ещё выполняется сценарий"));
        }
        let mut reply = match cmd {
            Command::UiInspect(a) => Reply::ok(self.frame.describe(a)),
            Command::DialogueValidate(a) => {
                return narrative::check_graph(ed, a, task.context("request_id")?);
            }
            Command::DialoguePreview(a) => {
                let mut data = self.playback.run(ed, self.tab, a)?;
                data["source"] = json!(self.mode);
                data["revision"] = json!(self.revision);
                self.events.push(json!({"action":a.action,"state":data}));
                Reply::ok(data)
            }
            Command::Capture(_) | Command::UiRun(_) => {
                let task = task.clone().context("Отсутствует идентификатор операции")?;
                let pending = Reply::pending(Status::Accepted, &task.id, "waiting_frame");
                self.script = Some(script::Script::new(task, &self.frame, cmd)?);
                pending
            }
            _ => {
                return Err(reject(
                    "wrong_context",
                    "Здесь нельзя выполнить эту команду",
                ));
            }
        };
        reply.data["test_id"] = json!(self.id);
        if let Command::DialoguePreview(a) = cmd
            && a.action != api::PreviewAction::State
        {
            let task = task.context("request_id")?;
            let pending = Reply::pending(Status::Accepted, &task.id, "composing_preview");
            self.transition = Some((task, reply, self.frame.id + 4));
            return Ok(pending);
        }
        Ok(reply)
    }
    pub(super) fn before(&mut self, ed: &Editor, raw: &mut egui::RawInput) {
        let synthetic = self.script.as_ref().is_some_and(|s| !s.single);
        inspect::begin(
            synthetic || self.mode == api::TestMode::Saved,
            self.mode == api::TestMode::Saved,
        );
        if let Err(err) = self.verify(ed) {
            self.failed = Some(failure(err));
            return;
        }
        if let Some(script) = &mut self.script {
            if !script.single {
                self.touched = true;
                // Input goes only to this egui pass. An editor already in the
                // background can be tested without requesting OS activation.
                // Actual loss of window focus interrupts us in App::window_event.
                raw.focused = true;
                raw.viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .focused = Some(true);
                raw.events
                    .push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            }
            if let Err(e) = script.enter(&self.frame, raw, &mut self.input) {
                self.failed = Some(failure(e))
            }
        }
    }

    pub(super) fn after(
        &mut self,
        ctx: &egui::Context,
        ed: &Editor,
        size: [u32; 2],
        scale: f32,
        issue: Option<&str>,
    ) -> Option<Shot> {
        let blocked = inspect::Frame::end(&mut self.frame, ctx, ed, size, scale);
        self.input.end_frame();
        if self.failed.is_some() {
            return None;
        }
        if let Some(reason) = blocked {
            self.failed = Some(Reply::failed("explicit_command_required", reason));
            return None;
        }
        if tabs::active(ed) != Some(self.tab) {
            self.failed = Some(Reply::failed(
                "wrong_tab",
                "Сценарий вышел за пределы вкладки",
            ));
            return None;
        }
        if self.starting.is_some()
            && self.mode == api::TestMode::Saved
            && let Some(issue) = issue
        {
            self.failed = Some(Reply::failed("dependency_unavailable", issue));
            return None;
        }
        if self.frame.id >= 3
            && !self.frame.loading
            && let Some(task) = self.starting.take()
        {
            if task.cancelled() {
                self.starting = Some(task);
                return None;
            }
            self.metadata["frame_id"] = json!(self.frame.id);
            self.metadata["size"] = json!(self.frame.size);
            self.metadata["scale"] = json!(self.frame.scale);
            task.finish(Reply::ok(self.metadata.clone()));
        }
        if self
            .transition
            .as_ref()
            .is_some_and(|(_, _, after)| *after <= self.frame.id)
            && !self.frame.loading
        {
            let (task, mut result, _) = self.transition.take().unwrap();
            result.data["frame_id"] = json!(self.frame.id);
            task.finish(result)
        }
        let script = self.script.as_mut()?;
        if script.single && self.frame.loading {
            return None;
        }
        if !script.single {
            if ed
                .stories
                .current()
                .is_some_and(|t| t.graph.preview.is_some())
            {
                self.playback.claim(ed, self.tab)
            }
            if self.frame.rev != self.revision {
                self.changed = true;
                self.revision = self.frame.rev;
            }
        }
        let (target, camera_id, label) = script.after(&self.frame)?;
        if camera_id.is_some() && target != api::CaptureTarget::Camera {
            self.failed = Some(Reply::failed(
                "invalid_operation",
                "camera_id допустим только для камеры",
            ));
            return None;
        }
        if (target == api::CaptureTarget::Viewport && ed.active_tab().is_none())
            || (target == api::CaptureTarget::Camera
                && ed.active_scene().is_none_or(|t| {
                    camera_id.is_some_and(|id| t.document.camera_for_node(id).is_none())
                }))
        {
            self.failed = Some(Reply::failed(
                "capture_unavailable",
                "Сцена или камера недоступна",
            ));
            return None;
        }
        let single = script.single;
        let (tx, rx) = mpsc::channel();
        self.pixels = Some(rx);
        Some(Shot::new(self, target, camera_id, label, single, tx))
    }
    pub(super) fn abort_input(&mut self, work: &mut Workspace, ctx: &egui::Context) {
        if !self.touched {
            return;
        }
        self.input = SceneInput::default();
        work.view.cancel_gesture(&mut work.editor);
        work.editor.dragged_model = None;
        if let Some(tab) = work.editor.stories.current_mut() {
            tab.graph.link = None
        }
        ctx.stop_dragging();
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id)
            }
        });
        ctx.input_mut(|i| {
            i.pointer = egui::PointerState::default();
            i.keys_down.clear();
            i.modifiers = egui::Modifiers::NONE;
        });
        egui::DragAndDrop::clear_payload(ctx);
        ctx.request_repaint();
        self.touched = false;
    }
    pub(super) fn interrupt(
        &mut self,
        work: &mut Workspace,
        ctx: &egui::Context,
        code: &str,
        why: &str,
    ) {
        self.interrupted = Some(why.to_owned());
        self.playback.stop(&mut work.editor);
        self.abort_input(work, ctx);
        if let Some(task) = self.starting.take() {
            let mut r = if code == "cancelled" {
                jobs::cancelled()
            } else {
                Reply::failed(code, why)
            };
            r.data = json!({"directory":self.dir,"test_id":self.id});
            task.finish(r)
        }
        if let Some((task, result, _)) = self.transition.take() {
            let mut reply = Reply::failed(code, why);
            reply.status = Status::Partial;
            reply.data = result.data;
            task.finish(reply)
        }
        if let Some(script) = self.script.take() {
            let mut r = Reply::failed(code, why);
            r.data = script.progress();
            if script.index > 0 || script.revision != self.revision {
                r.status = Status::Partial
            } else if code == "cancelled" {
                r.status = Status::Cancelled
            }
            self.finish_script(script, r)
        }
        self.pixels = None;
        self.failed = None;
        ctx.request_repaint();
    }
    fn finish_script(&mut self, script: script::Script, mut reply: Reply) {
        reply.data["test_id"] = json!(self.id);
        reply.data["revision"] = json!(self.revision);
        reply.effects["changed_tabs"] = if self.revision != script.revision {
            json!([self.tab])
        } else {
            json!([])
        };
        self.events.push(json!({"request_id":script.task.id,"status":reply.status,"error":reply.error,"result":reply.data}));
        script.task.finish(reply);
    }
    pub(super) fn tick(&mut self, work: &mut Workspace, ctx: &egui::Context) {
        if self.interrupted.is_some() {
            return;
        }
        if self.playback.owned()
            && work
                .editor
                .stories
                .get(self.tab)
                .is_some_and(|t| t.graph.preview.is_none())
        {
            self.playback.stop(&mut work.editor);
        }
        if self.starting.as_ref().is_some_and(|t| t.cancelled())
            || self
                .transition
                .as_ref()
                .is_some_and(|(t, _, _)| t.cancelled())
            || self.script.as_ref().is_some_and(|s| s.task.cancelled())
        {
            return self.interrupt(work, ctx, "cancelled", "Проверка отменена");
        }
        if (self.starting.is_some() || self.transition.is_some())
            && self.last.elapsed() > Duration::from_secs(10)
        {
            return self.interrupt(
                work,
                ctx,
                "capture_unavailable",
                "Окно не предоставило кадр",
            );
        }
        if self
            .script
            .as_ref()
            .is_some_and(|s| Instant::now() > s.deadline)
        {
            return self.interrupt(work, ctx, "timeout", "Превышен срок сценария");
        }
        if let Some(err) = self.failed.take().and_then(|e| e.error) {
            if self.starting.is_some()
                || matches!(err.code.as_str(), "wrong_tab" | "conflict" | "focus_lost")
            {
                return self.interrupt(work, ctx, &err.code, &err.message);
            }
            if let Some(script) = self.script.take() {
                self.abort_input(work, ctx);
                self.pixels = None;
                let mut r = Reply::failed(&err.code, err.message);
                r.data = script.progress();
                if script.index > 0 || script.revision != self.revision {
                    r.status = Status::Partial
                }
                self.finish_script(script, r)
            }
        }
        let Some(script) = &mut self.script else {
            return;
        };
        if let Some(rx) = &self.pixels {
            match rx.try_recv() {
                Ok(Ok(encoded)) => {
                    self.pixels = None;
                    self.frames.push(encoded.data.clone());
                    script.finish_capture(&encoded.data);
                    if script.single {
                        let mut reply = Reply::ok(encoded.data);
                        reply.png = encoded.png;
                        let script = self.script.take().unwrap();
                        self.finish_script(script, reply);
                        return;
                    }
                }
                Ok(Err(e)) => {
                    self.pixels = None;
                    self.failed = Some(failure(e));
                    (self.wake)();
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                _ => {
                    return self.interrupt(
                        work,
                        ctx,
                        "capture_unavailable",
                        "Изображение потеряно",
                    );
                }
            }
        }
        if script.done() {
            let script = self.script.take().unwrap();
            let mut r = Reply::ok(script.progress());
            if script.held() {
                self.abort_input(work, ctx);
                r.status = Status::Partial;
                r.error = Some(api::Problem {
                    code: "unbalanced_input".into(),
                    message: "Незавершённый жест остановлен".into(),
                });
            }
            self.finish_script(script, r)
        }
    }
    pub(super) fn end(
        mut self,
        work: &mut Workspace,
        ctx: &egui::Context,
        reason: &str,
    ) -> Result<Reply> {
        let interrupted = self.interrupted.clone();
        let unfinished =
            self.starting.is_some() || self.transition.is_some() || self.script.is_some();
        self.interrupt(work, ctx, "cancelled", reason);
        let report = self.dir.join("report.json");
        let mut result = self.metadata;
        result["ended_unix_ms"] = json!(unix_ms());
        result["reason"] = json!(interrupted.as_deref().unwrap_or(reason));
        result["interrupted"] = json!(interrupted.is_some() || unfinished || reason != "test_end");
        result["status"] = if result["interrupted"] == true {
            json!(Status::Cancelled)
        } else if self.events.iter().any(|event| {
            matches!(
                event["status"].as_str(),
                Some("failed" | "partial" | "cancelled")
            )
        }) {
            json!(Status::Partial)
        } else {
            json!(Status::Succeeded)
        };
        result["events"] = json!(self.events);
        result["frames"] = json!(self.frames);
        result["final_tabs"] = json!(tabs::snapshot(&work.editor));
        result["changed_tabs"] = if self.changed {
            json!([self.tab])
        } else {
            json!([])
        };
        result["report"] = json!(report);
        // The saved worker knows only the result of the frame sequence. Its
        // supervisor adds the disconnect reason and the copy cleanup result.
        // Publish once, so observers can never read a provisional success.
        if self.mode == api::TestMode::Live {
            crate::files::atomic_write(&report, &serde_json::to_vec_pretty(&result)?)?;
        }
        Ok(Reply::ok(result))
    }
}
