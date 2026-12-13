mod browser_ui;
mod editor;
mod effects;
mod files;
mod import;
mod navigation;
mod selection;
mod selection_outline;
mod sidebar;
mod theme;
mod thumbnails;
mod transform;
mod transform_panel;
mod tree_drag;
mod tree_order;
mod ui;
mod view;

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use astrae_render::{Gpu, vulkan_instance};
use editor::Editor;
use navigation::SceneInput;
use view::{Preview, View};
use wgpu::CurrentSurfaceTexture;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, DeviceId, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

fn main() -> Result<()> {
    let mut project = std::env::current_dir()?;
    let mut player = std::env::current_exe()?.with_file_name("astrae.exe");
    let mut open = None;
    let mut zoom: Option<f32> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(flag) = args.next() {
        let path = || format!("missing path after {}", flag.to_string_lossy());
        match flag.to_str() {
            Some("--project") => project = args.next().with_context(path)?.into(),
            Some("--player") => {
                player = PathBuf::from(args.next().with_context(path)?).canonicalize()?
            }
            Some("--open") => open = Some(PathBuf::from(args.next().with_context(path)?)),
            Some("--ui-scale") => {
                let factor = args.next().with_context(path)?.to_string_lossy().parse()?;
                ensure!(
                    (0.75..=2.0).contains(&factor),
                    "UI scale must be in 0.75..=2"
                );
                zoom = Some(factor);
            }
            Some("--help" | "-h") => {
                println!(
                    "Usage: astrae-editor [--project DIR] [--open ASSET_RELATIVE_SCENE] [--player EXE] [--ui-scale FACTOR]"
                );
                return Ok(());
            }
            _ => bail!("unknown option {}", flag.to_string_lossy()),
        }
    }

    let mut editor = Editor::new(&project, player)?;
    if let Some(path) = open {
        editor.open(path)?;
        editor.tabs.remove(0);
        editor.active = 0;
    }
    let mut app = App {
        editor,
        shell: ui::Shell::default(),
        view: View::default(),
        display: None,
        failed: None,
        zoom,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.failed.map_or(Ok(()), Err)
}

struct App {
    editor: Editor,
    shell: ui::Shell,
    view: View,
    display: Option<Display>,
    failed: Option<anyhow::Error>,
    zoom: Option<f32>,
}

struct Display {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    gpu: Gpu,
    config: wgpu::SurfaceConfiguration,
    context: egui::Context,
    input: egui_winit::State,
    scene_input: SceneInput,
    ui: egui_wgpu::Renderer,
    preview: Preview,
}

impl Display {
    fn new(events: &ActiveEventLoop, zoom: Option<f32>) -> Result<Self> {
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title("Astrae Editor")
                    .with_window_icon(
                        winit::window::Icon::from_rgba(theme::LOGO.to_vec(), 48, 48).ok(),
                    )
                    .with_decorations(false)
                    .with_min_inner_size(LogicalSize::new(740., 510.))
                    .with_inner_size(LogicalSize::new(1440., 880.)),
            )?,
        );
        let instance = vulkan_instance();
        let surface = instance.create_surface(window.clone())?;
        let gpu = pollster::block_on(Gpu::new(&instance, Some(&surface), false))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .context("Vulkan surface configuration")?;
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&gpu.device, &config);
        let context = egui::Context::default();
        if let Some(scale) = zoom {
            context.set_zoom_factor(scale / window.scale_factor() as f32);
        }
        theme::style(&context);
        let input = egui_winit::State::new(
            context.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let mut ui = egui_wgpu::Renderer::new(&gpu.device, config.format, Default::default());
        effects::install_stars(&mut ui, &gpu.device, config.format);
        effects::install_orbital(&mut ui, &gpu.device, config.format);
        effects::install_handles(&mut ui, &gpu.device, config.format);
        effects::install_buttons(&mut ui, &gpu.device, config.format);
        let preview = Preview::new(&gpu, &mut ui);
        Ok(Self {
            window,
            surface,
            gpu,
            config,
            context,
            input,
            scene_input: SceneInput::default(),
            ui,
            preview,
        })
    }

    fn resize(&mut self, w: u32, h: u32) {
        if w != 0 && h != 0 {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.gpu.device, &self.config);
            self.window.request_redraw();
        }
    }

    fn draw(&mut self, editor: &mut Editor, shell: &mut ui::Shell, view: &mut View) -> Result<()> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        editor.check_player();
        self.sync_preview(editor)?;

        if !view.piloting()
            && editor
                .active_scene()
                .is_some_and(|tab| tab.selection.active() == Some(selection::Target::Camera))
        {
            self.preview.init_camera_image(&self.gpu, &mut self.ui);
        }
        let raw = self.input.take_egui_input(&self.window);
        let output = self.context.run_ui(raw, |ui| {
            shell.show(
                ui,
                editor,
                view,
                &self.preview,
                &self.window,
                &self.scene_input,
            )
        });
        self.scene_input.end_frame();
        self.input
            .handle_platform_output(&self.window, output.platform_output);
        if editor.exit {
            return Ok(());
        }
        let view = shell.render_view(editor, view);
        let render_scene = editor.active_tab().is_some();
        if render_scene {
            self.preview
                .resize(&self.gpu, &mut self.ui, view.rect, output.pixels_per_point);
            self.sync_preview(editor)?;
        }
        let jobs = self
            .context
            .tessellate(output.shapes, output.pixels_per_point);
        for (id, delta) in &output.textures_delta.set {
            self.ui
                .update_texture(&self.gpu.device, &self.gpu.queue, *id, delta);
        }
        let texture = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(texture)
            | CurrentSurfaceTexture::Suboptimal(texture) => Some(texture),
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                None
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => None,
            CurrentSurfaceTexture::Validation => bail!("editor surface validation failed"),
        };
        if let Some(texture) = texture {
            let swap_view = texture.texture.create_view(&Default::default());
            let mut encoder = self.gpu.encoder();
            if render_scene {
                self.preview.encode(&self.gpu, &mut encoder, view)?;
                if view.camera_card_visible
                    && let Some(tab) = editor.active_scene()
                {
                    self.preview.encode_camera(
                        &self.gpu,
                        &mut encoder,
                        tab.document.camera,
                        tab.document.light,
                    )?;
                }
            }
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.config.width, self.config.height],
                pixels_per_point: output.pixels_per_point,
            };
            let command_buffers = self.ui.update_buffers(
                &self.gpu.device,
                &self.gpu.queue,
                &mut encoder,
                &jobs,
                &screen,
            );
            {
                let mut pass = encoder
                    .begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("Editor UI"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &swap_view,
                            resolve_target: None,
                            depth_slice: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    })
                    .forget_lifetime();
                self.ui.render(&mut pass, &jobs, &screen);
            }
            self.gpu
                .queue
                .submit(command_buffers.into_iter().chain([encoder.finish()]));
            self.window.pre_present_notify();
            texture.present();
        }
        for id in &output.textures_delta.free {
            self.ui.free_texture(id);
        }
        Ok(())
    }

    fn sync_preview(&mut self, editor: &mut Editor) -> Result<()> {
        if let Some(tab) = editor.tabs.get(editor.active) {
            self.preview.sync(
                &self.gpu,
                &tab.document,
                &editor.root,
                std::mem::take(&mut editor.assets_changed),
            )?;
        }
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_some() {
            return;
        }
        match Display::new(events, self.zoom) {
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
        display.scene_input.event(&event);
        let response = display.input.on_window_event(&display.window, &event);
        if response.repaint {
            display.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => {
                self.view.finish_editing(&mut self.editor);
                self.editor.request_exit();
                display.window.request_redraw();
            }
            WindowEvent::Resized(size) => display.resize(size.width, size.height),
            WindowEvent::RedrawRequested => {
                if let Err(error) = display.draw(&mut self.editor, &mut self.shell, &mut self.view)
                {
                    self.failed = Some(error);
                    events.exit();
                }
            }
            _ => {}
        }
        if self.editor.exit {
            events.exit();
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let Some(display) = &mut self.display
            && let DeviceEvent::MouseMotion { delta: (x, y) } = event
        {
            display.scene_input.motion += egui::vec2(x as f32, y as f32);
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

#[cfg(test)]
#[path = "../../../ai-tests/editor/checks.rs"]
mod checks;
