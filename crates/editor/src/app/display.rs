use std::sync::Arc;

use anyhow::Result;
use astrae_platform::WindowSurface;
use winit::{dpi::LogicalSize, event_loop::ActiveEventLoop, window::Window};

use crate::{
    editor::Editor,
    effects,
    navigation::SceneInput,
    preview::{Preview, PreviewScene},
    project_manager::{
        Action, Manager,
        window::{ChromeInput, Placement},
    },
    theme, ui,
    view::View,
};
pub(super) struct Display {
    pub(super) window: Arc<Window>,
    surface: WindowSurface,
    pub(super) context: egui::Context,
    pub(super) input: egui_winit::State,
    pub(super) chrome_input: ChromeInput,
    pub(super) placement: Placement,
    pub(super) scene_input: SceneInput,
    ui: egui_wgpu::Renderer,
    preview: Preview,
    scene: PreviewScene,
}

impl Display {
    pub(super) fn new(events: &ActiveEventLoop, zoom: Option<f32>, manager: bool) -> Result<Self> {
        let (title, size, minimum) = if manager {
            (
                "Astrae Editor — проекты",
                LogicalSize::new(1100., 760.),
                LogicalSize::new(760., 520.),
            )
        } else {
            (
                "Astrae Editor",
                LogicalSize::new(1440., 880.),
                LogicalSize::new(740., 510.),
            )
        };
        let attributes = Window::default_attributes()
            .with_title(title)
            .with_window_icon(winit::window::Icon::from_rgba(theme::LOGO.to_vec(), 48, 48).ok())
            .with_decorations(false)
            .with_min_inner_size(minimum)
            .with_inner_size(size);
        let attributes = astrae_platform::window::attributes(attributes);
        let window = Arc::new(events.create_window(attributes)?);
        Placement::fit(&window);
        let surface = WindowSurface::new(window.clone(), false)?;
        astrae_platform::window::round_corners(&window);
        let gpu = &surface.gpu;
        let config = &surface.config;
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
        effects::install_orbital(&mut ui, &gpu.device, config.format);
        effects::install_stars(&mut ui, &gpu.device, config.format);
        effects::install_buttons(&mut ui, &gpu.device, config.format, manager);
        if manager {
            effects::install_manager_ambience(&mut ui, &gpu.device, config.format);
        } else {
            effects::install_handles(&mut ui, &gpu.device, config.format);
        }
        let preview = Preview::new(gpu, &mut ui);
        Ok(Self {
            window,
            surface,
            context,
            input,
            chrome_input: ChromeInput::default(),
            placement: Placement::default(),
            scene_input: SceneInput::default(),
            ui,
            preview,
            scene: PreviewScene::default(),
        })
    }

    pub(super) fn resize(&mut self, w: u32, h: u32) {
        if w != 0 && h != 0 {
            self.surface.resize(w, h);
            self.window.request_redraw();
        }
    }

    pub(super) fn draw(
        &mut self,
        editor: &mut Editor,
        shell: &mut ui::Shell,
        view: &mut View,
    ) -> Result<()> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        editor.check_player();
        self.sync_preview(editor)?;
        if editor
            .dragged_model
            .as_ref()
            .is_some_and(|path| astrae_assets::files::is_model(path))
        {
            self.preview.init_placement(&self.surface.gpu, &mut self.ui);
        }

        if !view.piloting()
            && editor
                .active_scene()
                .is_some_and(|tab| tab.selected_camera().is_some())
        {
            self.preview
                .init_camera_image(&self.surface.gpu, &mut self.ui);
        }
        let raw = self.input.take_egui_input(&self.window);
        let output = self.context.run_ui(raw, |ui| {
            shell.show(
                ui,
                editor,
                view,
                self.preview.content(&self.scene),
                (&self.window, &mut self.placement),
                &self.scene_input,
            )
        });
        self.scene_input.end_frame();
        if editor.exit {
            return Ok(());
        }
        let view = shell.render_view(editor, view);
        let render_scene = editor.active_tab().is_some();
        if render_scene {
            self.preview.resize(
                &self.surface.gpu,
                &mut self.ui,
                view.rect,
                output.pixels_per_point,
            );
            self.sync_preview(editor)?;
        }
        self.present(output, render_scene.then_some((&*editor, view)))
    }

    pub(super) fn draw_manager(&mut self, manager: &mut Manager) -> Result<Option<Action>> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(None);
        }
        let raw = self.input.take_egui_input(&self.window);
        let mut action = None;
        let output = self.context.run_ui(raw, |ui| {
            if let Some(next) = manager.show(ui, &self.window, &mut self.placement) {
                action = Some(next);
            }
        });
        self.present(output, None)?;
        Ok(action)
    }

    fn present(
        &mut self,
        mut output: egui::FullOutput,
        scene: Option<(&Editor, &mut View)>,
    ) -> Result<()> {
        if let Some(cursor) = self
            .chrome_input
            .resize_cursor(&self.window, &self.placement)
        {
            output.platform_output.cursor_icon = cursor;
        }
        self.input
            .handle_platform_output(&self.window, output.platform_output);
        let jobs = self
            .context
            .tessellate(output.shapes, output.pixels_per_point);
        for (id, delta) in &output.textures_delta.set {
            self.ui.update_texture(
                &self.surface.gpu.device,
                &self.surface.gpu.queue,
                *id,
                delta,
            );
        }
        if let Some(frame) = self.surface.acquire()? {
            let texture = frame.texture;
            let swap_view = texture.texture.create_view(&Default::default());
            let mut encoder = self.surface.gpu.encoder();
            if let Some((editor, view)) = scene {
                self.preview
                    .encode(&self.surface.gpu, &mut encoder, &mut self.scene, view)?;
                if view.camera_card_visible
                    && let Some(tab) = editor.active_scene()
                    && let Some((_, camera)) = tab.selected_camera()
                {
                    self.preview.encode_camera(
                        &self.surface.gpu,
                        &mut encoder,
                        &mut self.scene,
                        camera,
                        tab.document.light,
                    )?;
                }
            }
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.surface.config.width, self.surface.config.height],
                pixels_per_point: output.pixels_per_point,
            };
            let command_buffers = self.ui.update_buffers(
                &self.surface.gpu.device,
                &self.surface.gpu.queue,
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
            self.surface
                .gpu
                .queue
                .submit(command_buffers.into_iter().chain([encoder.finish()]));
            self.window.pre_present_notify();
            texture.present();
            if frame.suboptimal {
                self.surface.reconfigure();
            }
        }
        for id in &output.textures_delta.free {
            self.ui.free_texture(id);
        }
        Ok(())
    }

    fn sync_preview(&mut self, editor: &mut Editor) -> Result<()> {
        if let Some(tab) = editor.active_tab() {
            self.scene
                .sync(&tab.document, &editor.root, editor.assets_changed)?;
            if std::mem::take(&mut editor.assets_changed) {
                self.preview.reset_assets(&self.surface.gpu);
            }
        }
        Ok(())
    }
}
