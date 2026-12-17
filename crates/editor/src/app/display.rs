use std::sync::Arc;

use anyhow::Result;
use astrae_platform::WindowSurface;
use winit::{dpi::LogicalSize, event_loop::ActiveEventLoop, window::Window};

use crate::{
    editor::{Editor, deletion::CaptureRequest},
    effects,
    navigation::SceneInput,
    preview::{Preview, PreviewScene},
    project_manager::{
        Action, Manager,
        window::{ChromeInput, Placement},
    },
    selection, theme, ui,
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
    capture: Option<egui_wgpu::capture::CaptureState>,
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
        effects::install_delete(&mut ui, &gpu.device, config.format);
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
            capture: None,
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

        if !view.piloting()
            && editor
                .active_scene()
                .is_some_and(|tab| tab.selection.active() == Some(selection::Target::Camera))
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
        let capture = editor.browser_capture_request();
        let capture_id = capture.map(|request| request.id);
        let snapshot =
            self.present(output, render_scene.then_some((&*editor, view)), capture)?;
        if let Some(id) = capture_id {
            editor.receive_browser_snapshot(id, snapshot);
        }
        Ok(())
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
        let _ = self.present(output, None, None)?;
        Ok(action)
    }

    fn present(
        &mut self,
        mut output: egui::FullOutput,
        scene: Option<(&Editor, &View)>,
        capture: Option<CaptureRequest>,
    ) -> Result<Option<egui::ColorImage>> {
        let pixels_per_point = output.pixels_per_point;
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
        let mut captured = None;
        if let Some(frame) = self.surface.acquire()? {
            let swap_view = frame.texture.texture.create_view(&Default::default());
            let capture_target = if capture.is_some() {
                let state = self.capture.get_or_insert_with(|| {
                    egui_wgpu::capture::CaptureState::new(
                        &self.surface.gpu.device,
                        &frame.texture.texture,
                    )
                });
                state.update(&self.surface.gpu.device, &frame.texture.texture);
                let format = state.texture.format();
                Some((state.texture.create_view(&Default::default()), format))
            } else {
                None
            };
            let target_view = capture_target
                .as_ref()
                .map_or(&swap_view, |(view, _)| view);
            let mut encoder = self.surface.gpu.encoder();
            if let Some((editor, view)) = scene {
                self.preview
                    .encode(&self.surface.gpu, &mut encoder, &mut self.scene, view)?;
                if view.camera_card_visible
                    && let Some(tab) = editor.active_scene()
                {
                    self.preview.encode_camera(
                        &self.surface.gpu,
                        &mut encoder,
                        &mut self.scene,
                        tab.document.camera,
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
            let capture_buffer = if capture.is_some() {
                self.capture.as_mut().map(|state| {
                    state.copy_textures(
                        &self.surface.gpu.device,
                        &frame.texture,
                        &mut encoder,
                    )
                })
            } else {
                None
            };
            self.surface
                .gpu
                .queue
                .submit(command_buffers.into_iter().chain([encoder.finish()]));
            self.window.pre_present_notify();
            frame.texture.present();
            if frame.suboptimal {
                self.surface.reconfigure();
            }
            if let (Some(buffer), Some((_, format))) = (capture_buffer, capture_target.as_ref())
                && let Some(request) = capture
            {
                let width = self.surface.config.width;
                let height = self.surface.config.height;
                if let Some(image) = read_capture(&self.surface.gpu.device, &buffer, *format, width, height)
                {
                    let ppp = pixels_per_point;
                    let min_x = (request.rect.min.x * ppp).floor().max(0.) as usize;
                    let min_y = (request.rect.min.y * ppp).floor().max(0.) as usize;
                    let max_x = ((request.rect.max.x * ppp).ceil() as usize).min(image.size[0]);
                    let max_y = ((request.rect.max.y * ppp).ceil() as usize).min(image.size[1]);
                    if max_x > min_x && max_y > min_y {
                        captured = Some(image.region_by_pixels(
                            [min_x, min_y],
                            [max_x - min_x, max_y - min_y],
                        ));
                    }
                }
            }
        }
        for id in &output.textures_delta.free {
            self.ui.free_texture(id);
        }
        Ok(captured)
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

fn read_capture(
    device: &wgpu::Device,
    buffer: &wgpu::Buffer,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> Option<egui::ColorImage> {
    let channels = match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => [0, 1, 2, 3],
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => [2, 1, 0, 3],
        _ => return None,
    };
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
    receiver.recv().ok()?.ok()?;
    let data = slice.get_mapped_range();
    let row_bytes = width as usize * 4;
    let padded = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    for row in data.chunks(padded) {
        for pixel in row[..row_bytes].chunks_exact(4) {
            pixels.push(egui::Color32::from_rgba_premultiplied(
                pixel[channels[0]],
                pixel[channels[1]],
                pixel[channels[2]],
                pixel[channels[3]],
            ));
        }
    }
    drop(data);
    buffer.unmap();
    Some(egui::ColorImage::new(
        [width as usize, height as usize],
        pixels,
    ))
}

#[cfg(test)]
mod tests {
    use super::read_capture;

    #[test]
    #[ignore = "requires a GPU"]
    fn capture_readback_unpads_rows_and_swaps_bgra() {
        let instance = astrae_render::platform_instance();
        let gpu = pollster::block_on(astrae_render::Gpu::new(&instance, None, false)).unwrap();
        for (format, bgra) in [
            (wgpu::TextureFormat::Rgba8UnormSrgb, false),
            (wgpu::TextureFormat::Bgra8UnormSrgb, true),
        ] {
            let width = 5u32;
            let height = 3u32;
            let mut bytes = Vec::new();
            for index in 0..(width * height) {
                let rgba = [index as u8 * 3, index as u8 * 5, index as u8 * 7, 255];
                if bgra {
                    bytes.extend([rgba[2], rgba[1], rgba[0], rgba[3]]);
                } else {
                    bytes.extend(rgba);
                }
            }
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("capture readback test"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            gpu.queue.write_texture(
                texture.as_image_copy(),
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            let padded = (width as usize * 4)
                .next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("capture readback buffer"),
                size: (padded * height as usize) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = gpu.encoder();
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded as u32),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            gpu.queue.submit([encoder.finish()]);
            let image = read_capture(&gpu.device, &buffer, format, width, height).unwrap();
            assert_eq!(image.size, [width as usize, height as usize]);
            for (index, pixel) in image.pixels.into_iter().enumerate() {
                assert_eq!(
                    pixel,
                    egui::Color32::from_rgba_premultiplied(
                        index as u8 * 3,
                        index as u8 * 5,
                        index as u8 * 7,
                        255
                    )
                );
            }
        }
    }
}
