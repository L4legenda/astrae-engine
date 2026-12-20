use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::Result;
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::WindowId,
};

use crate::{
    editor::Editor,
    project_manager::{Action, Manager, Project},
    project_manifest::Manifest,
    ui,
    view::View,
};

mod card_capture;
mod display;
mod profile;
mod repaint;
#[cfg(any(windows, target_os = "macos", test))]
mod tablet;

use profile::ProfileLog;

use display::Display;

pub(super) enum Mode {
    Manager(Box<Manager>),
    Workspace(Box<Workspace>),
}

pub(super) struct Workspace {
    pub(super) editor: Editor,
    shell: ui::Shell,
    view: View,
}

impl Workspace {
    pub(super) fn open(
        project: &Project,
        player: Option<PathBuf>,
        scene: Option<PathBuf>,
    ) -> Result<Self> {
        let mut editor = Editor::for_project(project, player)?;
        let scene = match scene {
            Some(scene) => Some(scene),
            None => Manifest::read(&project.manifest_path)?.startup_scene(&project.asset_root),
        };
        if let Some(scene) = scene {
            editor.open(scene)?;
            editor.tabs.remove(0);
            editor.active = 0;
        }
        Ok(Self {
            editor,
            shell: ui::Shell::default(),
            view: View::default(),
        })
    }
}

struct Wake {
    window: WindowId,
    deadline: Instant,
    pass: u64,
}

struct App {
    mode: Mode,
    player: Option<PathBuf>,
    display: Option<Display>,
    failed: Option<anyhow::Error>,
    zoom: Option<f32>,
    profile: Option<ProfileLog>,
    proxy: EventLoopProxy<Wake>,
    next_player_poll: Option<Instant>,
}

impl App {
    fn install_wakeup(proxy: &EventLoopProxy<Wake>, display: &Display) {
        let window = display.window.id();
        let proxy = proxy.clone();
        display.context.set_request_repaint_callback(move |info| {
            if let Some(deadline) = Instant::now().checked_add(info.delay) {
                let _ = proxy.send_event(Wake {
                    window,
                    deadline,
                    pass: info.current_cumulative_pass_nr,
                });
            }
        });
    }

    fn draw(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let Some(display) = self.display.as_mut() else {
            return Ok(());
        };
        if !display.repaint.visible() || display.window.is_minimized().unwrap_or(false) {
            return Ok(());
        }
        display.repaint.begin_frame();
        match &mut self.mode {
            Mode::Workspace(workspace) => {
                display.draw(
                    &mut workspace.editor,
                    &mut workspace.shell,
                    &mut workspace.view,
                )?;
                if workspace.editor.exit {
                    events.exit();
                }
            }
            Mode::Manager(manager) => {
                let Some(action) = display.draw_manager(manager)? else {
                    return Ok(());
                };
                if matches!(action, Action::Quit) {
                    events.exit();
                    return Ok(());
                }
                let result = manager.handle(action).and_then(|launch| {
                    let Some(project) = launch else {
                        return Ok(None);
                    };
                    let mut workspace = Workspace::open(&project, self.player.clone(), None)?;
                    let next_display =
                        Display::new(events, self.zoom, false, self.profile.clone())?;
                    if let Some(error) = manager.remember(&project) {
                        workspace.editor.status =
                            format!("Не удалось сохранить недавний проект: {error}");
                    }
                    Ok(Some((workspace, next_display)))
                });
                match result {
                    Ok(Some((workspace, next_display))) => {
                        Self::install_wakeup(&self.proxy, &next_display);
                        next_display.window.request_redraw();
                        self.display = Some(next_display);
                        self.mode = Mode::Workspace(Box::new(workspace));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        manager.report(error);
                        display.context.request_repaint();
                    }
                }
            }
        }
        Ok(())
    }
}

impl ApplicationHandler<Wake> for App {
    fn user_event(&mut self, _: &ActiveEventLoop, wake: Wake) {
        if let Some(display) = &mut self.display
            && display.window.id() == wake.window
            && display
                .context
                .cumulative_pass_nr()
                .saturating_sub(wake.pass)
                <= 1
        {
            display.repaint.request(wake.deadline);
        }
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_some() {
            return;
        }
        #[cfg(target_os = "macos")]
        set_dock_icon();
        let manager = matches!(self.mode, Mode::Manager(_));
        match Display::new(events, self.zoom, manager, self.profile.clone()) {
            Ok(display) => {
                Self::install_wakeup(&self.proxy, &display);
                display.window.request_redraw();
                self.display = Some(display);
            }
            Err(error) => {
                self.failed = Some(error);
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(display) = self
            .display
            .as_mut()
            .filter(|display| display.window.id() == id)
        else {
            return;
        };
        let mode = &self.mode;
        if display.chrome_input.event(
            |point| match mode {
                Mode::Workspace(workspace) => workspace.shell.can_drag_window(point),
                Mode::Manager(manager) => manager.can_drag_window(point),
            },
            &mut display.placement,
            &display.window,
            &display.context,
            &event,
        ) {
            return;
        }
        // Win32 window regions use physical pixels and do not follow the window size.
        #[cfg(windows)]
        if matches!(
            event,
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
        ) && !display.window.is_minimized().unwrap_or(false)
        {
            astrae_platform::window::round_corners(&display.window);
        }
        display.scene_input.event(&event);
        #[cfg(target_os = "macos")]
        let first = display.input.egui_input_mut().events.len();
        let response = display.input.on_window_event(&display.window, &event);
        #[cfg(target_os = "macos")]
        if matches!(mode, Mode::Workspace(workspace) if workspace.editor.images.current().is_some_and(|t| t.editing))
        {
            display
                .tablet
                .annotate(display.input.egui_input_mut(), first);
        } else {
            display.tablet.reset();
        }
        if response.repaint && !matches!(event, WindowEvent::RedrawRequested) {
            display.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => match &mut self.mode {
                Mode::Workspace(workspace) => {
                    workspace.view.finish_editing(&mut workspace.editor);
                    workspace.editor.request_exit();
                }
                Mode::Manager(_) => events.exit(),
            },
            WindowEvent::Resized(size) => display.resize(size.width, size.height),
            WindowEvent::Occluded(occluded) => {
                display.repaint.set_occluded(occluded, Instant::now())
            }
            WindowEvent::Focused(true) => display.repaint.set_occluded(false, Instant::now()),
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.draw(events) {
                    self.failed = Some(error);
                    events.exit();
                }
            }
            _ => {}
        }
        if let Mode::Workspace(workspace) = &self.mode
            && workspace.editor.exit
        {
            events.exit();
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let Some(display) = &mut self.display
            && let DeviceEvent::MouseMotion { delta: (x, y) } = event
        {
            display.scene_input.motion(egui::vec2(x as f32, y as f32));
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        let mut deadline = None;
        if let Some(display) = &mut self.display {
            if let Mode::Workspace(workspace) = &mut self.mode
                && workspace.editor.playing()
            {
                if self.next_player_poll.is_none_or(|at| at <= now) {
                    workspace.editor.check_player();
                    self.next_player_poll = Some(now + Duration::from_millis(250));
                    if !workspace.editor.playing() {
                        display.repaint.request(now);
                        self.next_player_poll = None;
                    }
                }
                deadline = self.next_player_poll;
            } else {
                self.next_player_poll = None;
            }

            if let Err(error) = display.poll_gpu() {
                self.failed = Some(error);
                events.exit();
                return;
            }
            if display.gpu_pending() {
                deadline = deadline
                    .into_iter()
                    .chain([now + Duration::from_millis(8)])
                    .min();
            }
            if !display.window.is_minimized().unwrap_or(false) {
                if display.repaint.take_due(now) {
                    display.window.request_redraw();
                }
                deadline = deadline.into_iter().chain(display.repaint.deadline()).min();
            }
        }
        events.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use crate::theme::{LOGO, LOGO_SIDE};

    const PADDING: u16 = 5;
    const SIDE: u16 = LOGO_SIDE + 2 * PADDING;
    let logo_stride = usize::from(LOGO_SIDE) * 4;
    let canvas_stride = usize::from(SIDE) * 4;
    let left = usize::from(PADDING) * 4;
    let mut canvas = [0; SIDE as usize * SIDE as usize * 4];
    let rows = canvas
        .chunks_exact_mut(canvas_stride)
        .skip(usize::from(PADDING));
    for (source, destination) in LOGO.chunks_exact(logo_stride).zip(rows) {
        destination[left..left + logo_stride].copy_from_slice(source);
    }
    astrae_platform::window::set_application_icon(&canvas, SIDE, SIDE);
}

pub(super) fn run(
    mode: Mode,
    player: Option<PathBuf>,
    zoom: Option<f32>,
    profile: Option<&Path>,
) -> Result<()> {
    let event_loop = EventLoop::<Wake>::with_user_event().build()?;
    let mut app = App {
        mode,
        player,
        display: None,
        failed: None,
        zoom,
        profile: profile.map(ProfileLog::open).transpose()?,
        proxy: event_loop.create_proxy(),
        next_player_poll: None,
    };
    event_loop.run_app(&mut app)?;
    app.failed.map_or(Ok(()), Err)
}
