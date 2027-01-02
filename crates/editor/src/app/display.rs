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
    mcp::{self, Shot},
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
    // MCP readbacks never pass through the destructive browser-card callback.
    test_capture: Option<(Shot, PendingCapture)>,
    offscreen: Option<wgpu::Texture>,
    worker_time: f64,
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
        worker: Option<&mcp::worker::Config>,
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
        let attributes = if worker.is_some() {
            attributes.with_visible(false).with_active(false)
        } else {
            attributes
        };
        let window = Arc::new(events.create_window(attributes)?);
        if worker.is_none() {
            Placement::fit(&window);
        }
        let mut surface = WindowSurface::with_profiling(window.clone(), false, profile.is_some())?;
        if !manager {
            surface.enable_copy_source();
        }
        if worker.is_none() {
            astrae_platform::window::round_corners(&window);
        }
        let gpu = &surface.gpu;
        let config = &surface.config;
        let offscreen = worker.map(|w| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Saved project editor frame"),
                size: wgpu::Extent3d {
                    width: w.size[0],
                    height: w.size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        });
        let context = egui::Context::default();
        if let Some(scale) = zoom {
            context.set_zoom_factor(if worker.is_some() {
                scale
            } else {
                scale / window.scale_factor() as f32
            });
        }
        theme::style(&context);
        if !manager {
            crate::thumbnails::install_gpu(&context, gpu);
        }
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
            effects::install_music(&mut ui, &gpu.device, config.format);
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
            offscreen,
            worker_time: 0.,
            test_capture: None,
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
        mut tests: Option<&mut mcp::Tests>,
    ) -> Result<()> {
        let size = self.window.inner_size();
        if self.offscreen.is_none() && (size.width == 0 || size.height == 0) {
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
        shell.poll_animations(editor, &mut self.scene);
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
        let mut raw = self.input.take_egui_input(&self.window);
        #[cfg(windows)]
        if !raw.hovered_files.is_empty() || !raw.dropped_files.is_empty() {
            if let Some(pos) = astrae_platform::window::cursor_position(&self.window) {
                let scale = egui_winit::pixels_per_point(&self.context, &self.window);
                raw.events.push(egui::Event::PointerMoved(egui::pos2(
                    pos.x as f32 / scale,
                    pos.y as f32 / scale,
                )));
            }
            if !raw.hovered_files.is_empty() {
                self.context
                    .request_repaint_after(std::time::Duration::from_millis(33));
            }
        }
        if let Some(texture) = &self.offscreen {
            self.worker_time += 1. / 60.;
            raw = egui::RawInput {
                focused: true,
                time: Some(self.worker_time),
                predicted_dt: 1. / 60.,
                ..Default::default()
            };
            let scale = self.context.zoom_factor();
            raw.screen_rect = Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(texture.width() as f32, texture.height() as f32) / scale,
            ));
            let vp = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
            vp.native_pixels_per_point = Some(1.);
            vp.inner_rect = raw.screen_rect;
            vp.focused = Some(true);
        }
        if let Some(t) = tests.as_deref_mut() {
            t.before(editor, &mut raw)
        }
        let synthetic = tests.as_ref().is_some_and(|t| t.synthetic());
        let scene_input = tests
            .as_ref()
            .and_then(|t| t.input())
            .unwrap_or(&self.scene_input);
        let output = measure(
            &mut sample,
            |s| &mut s.ui_layout,
            || {
                self.context.run_ui(raw, |ui| {
                    if tests.is_some() {
                        mcp::inspect::pass()
                    }
                    self.preview.begin_material(&self.context);
                    shell.show(
                        ui,
                        editor,
                        view,
                        self.preview.content(&self.scene),
                        (&self.window, &mut self.placement),
                        scene_input,
                    )
                })
            },
        );
        self.scene_input.end_frame();
        let mut shot = tests.and_then(|t| {
            t.after(
                &self.context,
                editor,
                self.render_size(),
                output.pixels_per_point,
                if editor.active_tab().is_some_and(|tab| !tab.is_image()) {
                    self.scene.render_error()
                } else {
                    None
                },
            )
        });
        if shot
            .as_ref()
            .is_some_and(|s| s.target == astrae_editor_protocol::CaptureTarget::Camera)
        {
            self.preview
                .init_camera_image(&self.surface.gpu, &mut self.ui);
        }
        if editor.exit {
            output.drop_without_applying_deltas();
            return Ok(());
        }
        let animation = shell.animation_sample();
        let view = shell.render_view(editor, view);
        let render_scene = editor.active_tab().is_some_and(|tab| !tab.is_image());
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
                || {
                    self.sync_preview(editor)?;
                    let hair = editor.active_scene().and_then(|tab| tab.hair_highlight());
                    self.scene.set_hair_highlight(hair);
                    self.scene.set_animation(animation, view.shading);
                    Ok(())
                },
            ) {
                output.drop_without_applying_deltas();
                return Err(error);
            }
        }
        if render_scene
            && let Some(error) = self.scene.render_error()
            && let Some(failed) = shot.take()
        {
            failed.fail(error)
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
            shot,
            synthetic,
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
        self.present(output, None, None, None, false, sample)?;
        Ok(action)
    }

    pub(super) fn gpu_pending(&self) -> bool {
        self.pending_capture.is_some()
            || self.test_capture.is_some()
            || self.profiler.as_ref().is_some_and(Profiler::pending)
    }

    pub(super) fn poll_gpu(&mut self) -> Result<()> {
        if let Some((_, pending)) = &self.test_capture {
            self.surface.gpu.device.poll(wgpu::PollType::Poll)?;
            if let Some((_, image)) = pending.complete() {
                let (shot, _) = self.test_capture.take().unwrap();
                shot.pixels(image);
            }
        }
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

    fn render_size(&self) -> [u32; 2] {
        self.offscreen.as_ref().map_or(
            [self.surface.config.width, self.surface.config.height],
            |t| [t.width(), t.height()],
        )
    }

    fn present(
        &mut self,
        mut output: egui::FullOutput,
        scene: Option<(&Editor, &mut View)>,
        capture: Option<CaptureRequest>,
        mut shot: Option<Shot>,
        synthetic: bool,
        mut sample: Option<Sample>,
    ) -> Result<()> {
        let pixels_per_point = output.pixels_per_point;
        if !synthetic && self.offscreen.is_none() {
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
        }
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
        let size = self.render_size();
        let acquired = if self.offscreen.is_none() {
            measure(&mut sample, |s| &mut s.acquire, || self.surface.acquire())?
        } else {
            None
        };
        if let Some(swap) = acquired
            .as_ref()
            .map(|f| &f.texture.texture)
            .or(self.offscreen.as_ref())
        {
            use astrae_editor_protocol::CaptureTarget as Target;
            let swap_view = swap.create_view(&Default::default());
            let lens = effects::narrative::PortraitLens::take(&self.context);
            let capture_target = (self.offscreen.is_none()
                && (lens.is_some()
                    || capture.is_some()
                    || shot.as_ref().is_some_and(|s| s.target == Target::Window))
                && {
                    !self
                        .surface
                        .config
                        .usage
                        .contains(wgpu::TextureUsages::COPY_SRC)
                })
            .then(|| {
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
            let camera = scene
                .as_ref()
                .and_then(|(ed, _)| ed.active_scene())
                .and_then(|tab| {
                    let request = shot.as_ref().filter(|s| s.target == Target::Camera)?;
                    let camera = match request.camera_id.or(tab.document.play_camera) {
                        Some(id) => tab.document.camera_for_node(id)?,
                        None => tab.document.camera,
                    };
                    Some((camera, tab.document.light))
                });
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
                        if self.scene.animated_materials() {
                            self.context
                                .request_repaint_after(std::time::Duration::from_millis(16));
                        }
                        self.preview.encode_material(
                            &self.surface.gpu,
                            &mut encoder,
                            &self.scene,
                            &editor.root,
                            &self.context,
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
                size_in_pixels: size,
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
                    if let Some(lens) = lens {
                        lens.apply(&self.surface.gpu, &mut self.ui, &mut encoder, target_view);
                    }
                    command_buffers
                },
            );
            let source = if let Some(target) = capture_target {
                target.composite(&mut encoder, &swap_view);
                &target.texture
            } else {
                swap
            };
            let mut test_readback = None;
            if let Some(shot) = shot.take() {
                if let Some(s) = &mut sample {
                    s.capture = true;
                }
                if let Some((camera, light)) = camera {
                    self.preview.encode_camera(
                        &self.surface.gpu,
                        &mut encoder,
                        &mut self.scene,
                        camera,
                        light,
                    )?;
                }
                let texture = match shot.target {
                    Target::Window => Some(source),
                    Target::Viewport => Some(self.preview.viewport_texture()),
                    Target::Camera => camera.and_then(|_| self.preview.camera_texture()),
                };
                let read = measure(
                    &mut sample,
                    |s| &mut s.capture_cpu,
                    || {
                        texture.and_then(|texture| {
                            let [w, h] = [texture.width(), texture.height()];
                            if self.test_capture.is_some()
                                || u64::from(w) * u64::from(h) > 8_388_608
                            {
                                return None;
                            }
                            let rect = egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(w as f32, h as f32),
                            );
                            CaptureReadback::encode(
                                &self.surface.gpu,
                                &mut encoder,
                                texture,
                                shot.frame,
                                rect,
                                1.,
                            )
                        })
                    },
                );
                if let Some(read) = read {
                    test_readback = Some((shot, read))
                } else {
                    shot.fail("Текстура недоступна, занята или больше 8 Мп")
                }
            }
            let readback = if let Some(request) = capture {
                if let Some(sample) = &mut sample {
                    sample.capture = true;
                }
                let readback = measure(
                    &mut sample,
                    |s| &mut s.capture_cpu,
                    || {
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
            if let Some(frame) = acquired {
                self.window.pre_present_notify();
                self.surface.gpu.queue.present(frame.texture);
            }
            frame_presented = true;
            if let Some(sample) = &mut sample {
                sample.presented = true;
            }
            if let Some((shot, readback)) = test_readback {
                self.test_capture = Some((shot, readback.map()))
            }
            if let Some(readback) = readback {
                self.pending_capture = Some(readback.map());
            }
        }
        if !frame_presented && let Some(shot) = shot {
            shot.fail("Поверхность окна ещё не готова");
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
