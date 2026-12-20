//! Test ownership, wakeups and isolation. The same frame runner drives either
//! the real window or a private copy rendered by a child process.
use super::*;
use crate::navigation::SceneInput;
pub(crate) use capture::Shot;
use live::Live;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
mod capture;
pub(crate) mod inspect;
mod live;
mod preview;
mod script;
mod snapshot;
pub(crate) mod worker;

const IDLE: Duration = Duration::from_secs(180);
fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
fn run_root() -> Result<PathBuf> {
    let root = std::env::var_os("ASTRAE_MCP_RUNS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if cfg!(windows) {
                PathBuf::from(r"G:\Astrae-Editor-Checks\mcp\runs")
            } else {
                std::env::temp_dir().join("astrae-mcp-runs")
            }
        });
    ensure!(root.is_absolute(), "Нужен абсолютный путь ASTRAE_MCP_RUNS");
    Ok(root)
}
fn make_run(id: &str, manifest: &Path) -> Result<PathBuf> {
    let root = run_root()?;
    let project = manifest
        .parent()
        .context("Нет папки проекта")?
        .canonicalize()?;
    ensure!(
        !root
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir)),
        "Нормализуйте путь каталога тестов"
    );
    let ancestor = root
        .ancestors()
        .find(|p| p.exists())
        .context("Нет доступного диска для тестов")?;
    ensure!(
        !ancestor.canonicalize()?.starts_with(&project),
        "Результаты хранятся за пределами проекта"
    );
    std::fs::create_dir_all(&root)?;
    ensure!(
        !root.canonicalize()?.starts_with(&project),
        "Нельзя писать кадры в исходный проект"
    );
    let dir = root.join(id);
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

pub(crate) struct Tests {
    active: Option<Live>,
    saved: Option<worker::Saved>,
    config: Option<worker::Config>,
    wake: jobs::Wake,
}
impl Tests {
    pub(super) fn new(wake: jobs::Wake, config: Option<worker::Config>) -> Self {
        Self {
            active: None,
            saved: None,
            config,
            wake,
        }
    }
    pub(super) fn state(&self) -> Value {
        let mut list = vec![];
        if let Some(t) = &self.active {
            list.push(json!({"test_id":t.id,"mode":t.mode,"frame_id":t.frame.id,"interrupted":t.interrupted}))
        }
        if let Some(t) = &self.saved
            && !t.finished()
        {
            list.push(json!({"test_id":t.id,"mode":"saved"}))
        }
        json!(list)
    }
    fn start(
        &mut self,
        work: &Workspace,
        request: &api::Request,
        task: jobs::Task,
        a: &api::TestStart,
        occupied: bool,
        visible: bool,
    ) -> Result<Reply> {
        let ed = &work.editor;
        let pending = Reply::pending(Status::Accepted, &task.id, "starting_test");
        if self.config.is_none() && a.mode.unwrap_or(api::TestMode::Saved) == api::TestMode::Saved {
            if self.saved.as_ref().is_some_and(|t| !t.finished()) {
                return Err(reject("busy", "Уже запущена фоновая проверка"));
            }
            ensure!(
                a.tab_id.is_none() && a.expected_revision.is_none(),
                "Для saved нужен путь сохранённого документа"
            );
            let path = a
                .path
                .as_deref()
                .ok_or_else(|| reject("not_saved", "Нужен путь сохранённого документа"))?;
            let document = assets::existing(&ed.root, path).map_err(|e| reject("not_saved", e))?;
            ensure!(ed.root.join(&document).is_file(), "Нужен файл ресурса");
            ensure!(
                !astrae_assets::files::is_json(&document),
                "Сначала импортируйте сцену и сохраните её как .scene"
            );
            let skipped = tabs::snapshot(ed)
                .into_iter()
                .filter(|t| t["dirty"] == true)
                .collect();
            let source = snapshot::Source {
                root: ed.root.clone(),
                manifest: ed.manifest_path.clone(),
                document,
                skipped,
            };
            self.saved = Some(worker::Saved::start(source, a, request, task)?);
            return Ok(pending);
        }
        if self.active.is_some() || occupied {
            return Err(reject("busy", "Завершите активную проверку или жест"));
        }
        if self.config.is_none() {
            if !visible {
                return Err(reject(
                    "capture_unavailable",
                    "Рабочее окно свёрнуто или перекрыто",
                ));
            }
            ensure!(
                a.path.is_none() && a.width.is_none() && a.height.is_none() && a.scale.is_none(),
                "Параметры копии неприменимы к рабочему окну"
            );
            let id = a.tab_id.context("Укажите tab_id")?;
            if tabs::active(ed) != Some(id) {
                return Err(reject("wrong_tab", "Активируйте вкладку перед проверкой"));
            }
            check(
                tabs::revision(ed, id)?,
                a.expected_revision.context("Укажите expected_revision")?,
            )?;
        }
        self.active = Some(Live::new(
            ed,
            request,
            task,
            self.wake.clone(),
            self.config.as_ref(),
        )?);
        Ok(pending)
    }
    pub(super) fn call(
        &mut self,
        work: &mut Workspace,
        ctx: &egui::Context,
        request: &api::Request,
        task: Option<jobs::Task>,
        occupied: bool,
        visible: bool,
    ) -> Result<Reply> {
        let cmd = &request.command;
        let client = request.client_id.as_str();
        if let Command::TestStart(a) = cmd {
            return self.start(
                work,
                request,
                task.context("request_id")?,
                a,
                occupied,
                visible,
            );
        }
        let id = cmd.test_id().context("test_id")?;
        if let Some(saved) = self
            .saved
            .as_ref()
            .filter(|s| s.id == id && s.client == client && !s.finished())
        {
            return saved.send(cmd, task.context("request_id")?);
        }
        let t = self
            .active
            .as_mut()
            .filter(|t| t.id == id && t.client == client)
            .ok_or_else(|| reject("test_closed", "Нет такой проверки у текущего клиента"))?;
        if matches!(cmd, Command::TestEnd(_)) {
            return self.active.take().unwrap().end(work, ctx, "test_end");
        }
        if !visible
            && self.config.is_none()
            && matches!(cmd, Command::Capture(_) | Command::UiRun(_))
        {
            return Err(reject("capture_unavailable", "Окно свёрнуто или перекрыто"));
        }
        t.handle(work, cmd, task)
    }
    pub(super) fn disconnect(&mut self, work: &mut Workspace, ctx: &egui::Context, client: &str) {
        if self.active.as_ref().is_some_and(|t| t.client == client) {
            let _ = self.active.take().unwrap().end(work, ctx, "disconnect");
        }
        if let Some(t) = &self.saved
            && t.client == client
        {
            t.shutdown()
        }
    }
    pub(super) fn input_active(&self) -> bool {
        self.active.as_ref().is_some_and(|s| {
            s.script.is_some()
                || s.starting.is_some()
                || s.transition.is_some()
                || s.playback.owned()
        })
    }
    pub fn is_active(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|t| t.interrupted.is_none())
    }
    pub fn synthetic(&self) -> bool {
        self.config.is_some()
            || self
                .active
                .as_ref()
                .is_some_and(|s| s.script.as_ref().is_some_and(|script| !script.single))
    }
    pub fn input(&self) -> Option<&SceneInput> {
        self.active
            .as_ref()
            .filter(|_| self.synthetic())
            .map(|t| &t.input)
    }
    pub fn before(&mut self, ed: &Editor, raw: &mut egui::RawInput) {
        if let Some(t) = &mut self.active {
            t.before(ed, raw)
        }
    }
    pub fn after(
        &mut self,
        ctx: &egui::Context,
        ed: &Editor,
        size: [u32; 2],
        scale: f32,
        issue: Option<&str>,
    ) -> Option<Shot> {
        self.active.as_mut()?.after(ctx, ed, size, scale, issue)
    }
    pub fn invalidate_geometry(&mut self) {
        if let Some(t) = self.active.as_mut() {
            t.frame.layout = t.frame.id + 1;
        }
    }
    pub fn manual(&mut self, work: &mut Workspace, ctx: &egui::Context, reason: &str) {
        if self.config.is_none()
            && let Some(t) = &mut self.active
            && t.interrupted.is_none()
        {
            t.interrupt(work, ctx, "interrupted", reason)
        }
    }
    pub fn tick(&mut self, work: &mut Workspace, ctx: &egui::Context) -> Option<Instant> {
        if self.saved.as_ref().is_some_and(|s| s.finished()) {
            self.saved.take();
        }
        let t = self.active.as_mut()?;
        t.tick(work, ctx);
        if t.interrupted.is_some() && t.metadata.get("frame_id").is_none() {
            let _ = self.active.take().unwrap().end(work, ctx, "start_failed");
            return None;
        }
        if t.last.elapsed() >= IDLE {
            let _ = self.active.take().unwrap().end(work, ctx, "expired");
            return None;
        }
        let mut deadline = t.last + IDLE;
        if let Some(s) = &t.script {
            deadline = deadline.min(s.deadline)
        }
        if t.starting.is_some() || t.transition.is_some() {
            deadline = deadline.min(t.last + Duration::from_secs(10))
        }
        Some(deadline)
    }
    pub fn needs_frame(&self) -> bool {
        self.active.as_ref().is_some_and(|t| {
            t.interrupted.is_none()
                && (t.starting.is_some()
                    || t.transition.is_some()
                    || t.script.as_ref().is_some_and(|s| !s.waiting_pixels))
        })
    }
}
