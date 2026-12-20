use std::sync::Arc;

use anyhow::Result;
use astrae_platform::WindowSurface;
use winit::{dpi::LogicalSize, event_loop::ActiveEventLoop, window::Window};

use super::{
    card_capture::{CaptureReadback, CaptureTarget, PendingCapture},
    profile::{ProfileLog, Profiler, Sample, measure},
    repaint::Repaint,
};

use crate::{
    editor::{Editor, deletion::CaptureRequest},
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
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) tablet: super::tablet::Tablet,
    ui: egui_wgpu::Renderer,
    capture: Option<CaptureTarget>,
    pending_capture: Option<PendingCapture>,
    captured: Option<(u64, Option<egui::ColorImage>)>,
    preview: Preview,
    scene: PreviewScene,
    profiler: Option<Profiler>,
    pub(super) repaint: Repaint,
}

impl Display {
    pub(super) fn new(
        events: &ActiveEventLoop,
        zoom: Option<f32>,
        manager: bool,
        profile: Option<ProfileLog>,
    ) -> Result<Self> {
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
        let attributes = astrae_platform::window::astrae_attributes()
            .with_title(title)
            .with_decorations(false)
            .with_min_inner_size(minimum)
            .with_inner_size(size);
        let attributes = astrae_platform::window::attributes(attributes);
        let window = Arc::new(events.create_window(attributes)?);
        Placement::fit(&window);
        let mut surface = WindowSurface::with_profiling(window.clone(), false, profile.is_some())?;
        if !manager {
            surface.enable_copy_source();
        }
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
        effects::install_delete(&mut ui, &gpu.device, config.format);
        effects::install_orbital(&mut ui, &gpu.device, config.format);
        effects::install_stars(&mut ui, &gpu.device, config.format);
        effects::install_buttons(&mut ui, &gpu.device, config.format, manager);
        if manager {
            effects::install_manager_ambience(&mut ui, &gpu.device, config.format);
        } else {
            effects::photo::install(&mut ui, &gpu.device, config.format);
            effects::ui_material::install(&mut ui, &gpu.device, config.format);
            effects::install_handles(&mut ui, &gpu.device, config.format);
        }
        let preview = Preview::new(gpu, &mut ui);
        let profiler = profile.map(|log| Profiler::new(log, gpu));
        Ok(Self {
            window,
            surface,
            context,
            input,
            chrome_input: ChromeInput::default(),
            placement: Placement::default(),
            scene_input: SceneInput::default(),
            #[cfg(any(windows, target_os = "macos"))]
            tablet: Default::default(),
            ui,
            capture: None,
            pending_capture: None,
            captured: None,
            preview,
            scene: PreviewScene::default(),
            profiler,
            repaint: Repaint::default(),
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
        let mut sample = self.start_profile(editor.browser.visible);
        editor.poll_images(&self.context);
        editor.poll_trash_update(&self.context);
        if let Some((id, snapshot)) = self.captured.take() {
            measure(
                &mut sample,
                |s| &mut s.capture_cpu,
                || editor.receive_browser_snapshot(id, snapshot),
            );
        }
        measure(
            &mut sample,
            |s| &mut s.scene_sync,
            || self.sync_preview(editor),
        )?;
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
        #[cfg(windows)]
        self.tablet.collect(
            &self.window,
            self.context.pixels_per_point(),
            self.input.egui_input_mut(),
            editor.images.current().is_some_and(|t| t.editing),
        );
        let raw = self.input.take_egui_input(&self.window);
        let output = measure(
            &mut sample,
            |s| &mut s.ui_layout,
            || {
                self.context.run_ui(raw, |ui| {
                    shell.show(
                        ui,
                        editor,
                        view,
                        self.preview.content(&self.scene),
                        (&self.window, &mut self.placement),
                        &self.scene_input,
                    )
                })
            },
        );
        self.scene_input.end_frame();
        if editor.exit {
            output.drop_without_applying_deltas();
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
            if let Err(error) = measure(
                &mut sample,
                |s| &mut s.scene_sync,
                || self.sync_preview(editor),
            ) {
                output.drop_without_applying_deltas();
                return Err(error);
            }
        }
        let capture = if self.pending_capture.is_none() && self.captured.is_none() {
            editor.browser_capture_request()
        } else {
            None
        };
        self.present(
            output,
            render_scene.then_some((&*editor, view)),
            capture,
            sample,
        )?;
        Ok(())
    }

    pub(super) fn draw_manager(&mut self, manager: &mut Manager) -> Result<Option<Action>> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(None);
        }
        let raw = self.input.take_egui_input(&self.window);
        let mut action = None;
        let mut sample = self.start_profile(false);
        let output = measure(
            &mut sample,
            |s| &mut s.ui_layout,
            || {
                self.context.run_ui(raw, |ui| {
                    if let Some(next) = manager.show(ui, &self.window, &mut self.placement) {
                        action = Some(next);
                    }
                })
            },
        );
        self.present(output, None, None, sample)?;
        Ok(action)
    }

    pub(super) fn gpu_pending(&self) -> bool {
        self.pending_capture.is_some() || self.profiler.as_ref().is_some_and(Profiler::pending)
    }

    pub(super) fn poll_gpu(&mut self) -> Result<()> {
        if let Some(pending) = &self.pending_capture {
            self.surface.gpu.device.poll(wgpu::PollType::Poll)?;
            if let Some(result) = pending.complete() {
                self.pending_capture = None;
                self.captured = Some(result);
                self.context.request_repaint();
            }
        }
        if let Some(profiler) = &mut self.profiler {
            profiler.collect(&self.surface.gpu)?;
        }
        Ok(())
    }

    fn start_profile(&self, browser_open: bool) -> Option<Sample> {
        Some(self.profiler.as_ref()?.begin(
            [self.surface.config.width, self.surface.config.height],
            browser_open,
        ))
    }

    fn present(
        &mut self,
        mut output: egui::FullOutput,
        scene: Option<(&Editor, &mut View)>,
        capture: Option<CaptureRequest>,
        mut sample: Option<Sample>,
    ) -> Result<()> {
        let pixels_per_point = output.pixels_per_point;
        if let Some(cursor) = self
            .chrome_input
            .resize_cursor(&self.window, &self.placement)
        {
            output.platform_output.cursor_icon = cursor;
        }
        if let Some(root) = output.viewport_output.get(&egui::ViewportId::ROOT) {
            for command in &root.commands {
                if let egui::ViewportCommand::CursorPosition(pos) = command {
                    let _ = self
                        .window
                        .set_cursor_position(winit::dpi::PhysicalPosition::new(
                            (pos.x * pixels_per_point) as f64,
                            (pos.y * pixels_per_point) as f64,
                        ));
                }
            }
        }
        // Toolbar paste follows the same platform input path as Ctrl+V.
        if output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| {
                v.commands
                    .iter()
                    .any(|c| matches!(c, egui::ViewportCommand::RequestPaste))
            })
            && let Some(value) = self.input.clipboard_text()
        {
            self.input
                .egui_input_mut()
                .events
                .push(egui::Event::Paste(value.replace("\r\n", "\n")));
            self.context.request_repaint();
        }
        self.input
            .handle_platform_output(&self.window, output.platform_output);
        let jobs = measure(
            &mut sample,
            |s| &mut s.ui_encode,
            || {
                self.context
                    .tessellate(output.shapes, output.pixels_per_point)
            },
        );
        let retired =
            effects::upload_textures(&mut self.ui, &self.surface.gpu, output.textures_delta);
        let mut slot = None;
        let mut frame_presented = false;
        if let Some(frame) = measure(&mut sample, |s| &mut s.acquire, || self.surface.acquire())? {
            let swap_view = frame.texture.texture.create_view(&Default::default());
            let capture_target = capture
                .filter(|_| {
                    !self
                        .surface
                        .config
                        .usage
                        .contains(wgpu::TextureUsages::COPY_SRC)
                })
                .map(|_| {
                    let gpu = &self.surface.gpu;
                    let size = [self.surface.config.width, self.surface.config.height];
                    let format = self.surface.config.format;
                    let state = self
                        .capture
                        .get_or_insert_with(|| CaptureTarget::new(gpu, size, format));
                    state.resize(gpu, size);
                    state
                });
            let target_view = capture_target
                .as_ref()
                .map_or(&swap_view, |target| &target.view);
            let mut encoder = self.surface.gpu.encoder();
            if let Some(profiler) = &self.profiler {
                slot = profiler.available_slot();
                if let Some(slot) = slot {
                    profiler.mark(slot, &mut encoder, 0);
                }
            }
            measure(
                &mut sample,
                |s| &mut s.viewport_encode,
                || -> Result<()> {
                    if let Some((editor, view)) = scene {
                        self.preview.encode(
                            &self.surface.gpu,
                            &mut encoder,
                            &mut self.scene,
                            view,
                        )?;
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
                    Ok(())
                },
            )?;
            if let Some((profiler, slot)) = self.profiler.as_ref().zip(slot) {
                profiler.mark(slot, &mut encoder, 1);
            }
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.surface.config.width, self.surface.config.height],
                pixels_per_point: output.pixels_per_point,
            };
            let command_buffers = measure(
                &mut sample,
                |s| &mut s.ui_encode,
                || {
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
                                timestamp_writes: self
                                    .profiler
                                    .as_ref()
                                    .zip(slot)
                                    .map(|(profiler, slot)| profiler.ui_timestamps(slot)),
                                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                    view: target_view,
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
                    command_buffers
                },
            );
            let readback = if let Some(request) = capture {
                if let Some(sample) = &mut sample {
                    sample.capture = true;
                }
                let readback = measure(
                    &mut sample,
                    |s| &mut s.capture_cpu,
                    || {
                        let source = if let Some(target) = capture_target {
                            target.composite(&mut encoder, &swap_view);
                            &target.texture
                        } else {
                            &frame.texture.texture
                        };
                        CaptureReadback::encode(
                            &self.surface.gpu,
                            &mut encoder,
                            source,
                            request.id,
                            request.rect,
                            pixels_per_point,
                        )
                    },
                );
                if readback.is_none() {
                    self.captured = Some((request.id, None));
                    self.context.request_repaint();
                }
                readback
            } else {
                None
            };
            if let Some((profiler, slot)) = self.profiler.as_ref().zip(slot) {
                profiler.resolve(slot, &mut encoder);
            }
            self.surface
                .gpu
                .queue
                .submit(command_buffers.into_iter().chain([encoder.finish()]));
            self.window.pre_present_notify();
            self.surface.gpu.queue.present(frame.texture);
            frame_presented = true;
            if let Some(sample) = &mut sample {
                sample.presented = true;
            }
            if frame.suboptimal {
                self.surface.reconfigure();
            }
            if let Some(readback) = readback {
                self.pending_capture = Some(readback.map());
            }
        }
        if self.surface.occluded() {
            self.repaint.surface_hidden(std::time::Instant::now());
        } else if !frame_presented {
            self.context
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        for id in retired {
            self.ui.free_texture(&id);
        }
        if let Some((profiler, sample)) = self.profiler.as_mut().zip(sample) {
            profiler.finish(slot, sample)?;
        }
        Ok(())
    }

    fn sync_preview(&mut self, editor: &mut Editor) -> Result<()> {
        let changed_files = std::mem::take(&mut editor.changed_files);
        if !changed_files.is_empty() && !editor.assets_changed {
            self.scene.invalidate_files(&editor.root, &changed_files);
        }
        if let Some(tab) = editor.active_tab() {
            self.scene
                .sync_tab(tab, &editor.root, editor.assets_changed)?;
            if std::mem::take(&mut editor.assets_changed) {
                self.preview.reset_assets(&self.surface.gpu);
            }
        }
        Ok(())
    }
}
