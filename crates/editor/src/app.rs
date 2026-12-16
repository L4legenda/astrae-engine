use std::{path::PathBuf, time::Duration};

use anyhow::Result;
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    window::WindowId,
};

use crate::{
    editor::Editor,
    project_manager::{Action, Manager, Project},
    project_manifest::Manifest,
    ui,
    view::View,
};

mod display;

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
    pub(super) fn open(project: &Project, player: PathBuf, scene: Option<PathBuf>) -> Result<Self> {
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

struct App {
    mode: Mode,
    player: PathBuf,
    display: Option<Display>,
    failed: Option<anyhow::Error>,
    zoom: Option<f32>,
}

impl App {
    fn draw(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let Some(display) = self.display.as_mut() else {
            return Ok(());
        };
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
                    let next_display = Display::new(events, self.zoom, false)?;
                    if let Some(error) = manager.remember(&project) {
                        workspace.editor.status =
                            format!("Не удалось сохранить недавний проект: {error}");
                    }
                    Ok(Some((workspace, next_display)))
                });
                match result {
                    Ok(Some((workspace, next_display))) => {
                        next_display.window.request_redraw();
                        self.display = Some(next_display);
                        self.mode = Mode::Workspace(Box::new(workspace));
                    }
                    Ok(None) => {}
                    Err(error) => manager.report(error),
                }
            }
        }
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_some() {
            return;
        }
        let manager = matches!(self.mode, Mode::Manager(_));
        match Display::new(events, self.zoom, manager) {
            Ok(display) => {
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
        display.scene_input.event(&event);
        let response = display.input.on_window_event(&display.window, &event);
        if response.repaint {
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
        if let Some(display) = &self.display {
            // Poll the preview process and present while the editor is visible.
            if !display.window.is_minimized().unwrap_or(false) {
                display.window.request_redraw();
            }
            events.set_control_flow(winit::event_loop::ControlFlow::wait_duration(
                Duration::from_millis(16),
            ));
        }
    }
}

pub(super) fn run(mode: Mode, player: PathBuf, zoom: Option<f32>) -> Result<()> {
    let mut app = App {
        mode,
        player,
        display: None,
        failed: None,
        zoom,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.failed.map_or(Ok(()), Err)
}
