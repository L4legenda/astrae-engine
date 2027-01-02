//! Restore a small part of an upscaled frame at display resolution. Replay the
//! intersecting scene, including occluders, using the existing frame uploads.
use super::*;
use std::ops::Range;

const PAD: f32 = 16.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    pub rect: [u32; 4],
    pub opacity: f32,
    pub filter: f32,
    pub scale: u32,
}

impl Region {
    fn new(
        rect: [u32; 4],
        output: [u32; 2],
        aa: AntiAliasing,
        previous_scale: Option<u32>,
        limit: u32,
    ) -> Option<Self> {
        let [_, _, width, height] = rect;
        let pixels = u64::from(width) * u64::from(height);
        let total = u64::from(output[0]) * u64::from(output[1]);
        let fraction = pixels as f32 / total.max(1) as f32;
        // A close-up already has ample source pixels. Fade out before the
        // extra fill cost exceeds eight percent of a native frame.
        let t = ((0.08 - fraction) / 0.02).clamp(0.0, 1.0);
        // A distant silhouette fits four samples within the same fill budget.
        // Integer scaling anchors the samples to the screen. Hysteresis keeps
        // a breathing animation from toggling the filter at the threshold.
        let threshold = if previous_scale == Some(1) {
            0.0185
        } else {
            0.02
        };
        let supersample = matches!(aa, AntiAliasing::Smaa | AntiAliasing::Taa)
            && fraction <= threshold
            && width.max(height) <= limit / 2;
        (t > 0.0 && width > 0 && height > 0).then_some(Self {
            scale: if supersample { 2 } else { 1 },
            rect,
            opacity: t * t * (3.0 - 2.0 * t),
            filter: match aa {
                _ if supersample => 0.0,
                AntiAliasing::Off => 0.0,
                AntiAliasing::Fxaa => 1.0,
                AntiAliasing::Smaa | AntiAliasing::Taa => 0.65,
            },
        })
    }

    /// Off-axis sub-frustum. The near plane and all projected depths are
    /// identical to the full view, including for orthographic cameras.
    fn projection(&self, output: [u32; 2]) -> Mat4 {
        let [x, y, w, h] = self.rect.map(|n| n as f32);
        let [width, height] = output.map(|n| n as f32);
        let mut crop = Mat4::from_scale(Vec3::new(width / w, height / h, 1.0));
        crop.w_axis.x = (width - w - 2.0 * x) / w;
        crop.w_axis.y = (2.0 * y + h - height) / h;
        crop
    }
}

pub(super) struct DetailPass {
    camera: wgpu::Buffer,
    pub(super) group: Option<wgpu::BindGroup>,
    outline: outline::OutlinePass,
    color: wgpu::TextureView,
    depth: ForwardDepth,
    contact: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    queue: DrawQueue,
    scale: u32,
}

impl DetailPass {
    fn attachments(device: &wgpu::Device, size: [u32; 2]) -> (wgpu::TextureView, ForwardDepth) {
        let limit = device.limits().max_texture_dimension_2d;
        let [width, height] = size.map(|n| n.next_multiple_of(64).min(limit));
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Native detail HDR"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        (
            color.create_view(&Default::default()),
            ForwardDepth::new(device, width, height),
        )
    }

    fn new(device: &wgpu::Device, outline: &outline::OutlinePass, size: [u32; 2]) -> Self {
        let (color, depth) = Self::attachments(device, size);
        Self {
            camera: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Native detail camera"),
                size: size_of::<CameraUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            group: None,
            outline: outline.separate_view(device),
            color,
            depth,
            contact: None,
            queue: DrawQueue::default(),
            scale: 1,
        }
    }

    fn ensure_size(&mut self, device: &wgpu::Device, [w, h]: [u32; 2]) {
        let size = self.color.texture().size();
        if w > size.width || h > size.height {
            // Preserve headroom for ordinary motion. Don't combine the maxima
            // of a tall crop and a wide one into an oversized attachment.
            let next = [size.width.clamp(w, w * 2), size.height.clamp(h, h * 2)];
            (self.color, self.depth) = Self::attachments(device, next);
            self.outline.reset_targets();
            self.contact = None;
            self.group = None;
        }
    }
}

impl PbrRenderer {
    /// After rendering and upscaling the same frame, draw its focus region
    /// once, before the UI. Returns the physical pixel rectangle, if active.
    pub fn render_detail_into(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        frame: &PbrFrame<'_>,
        focus: Range<usize>,
    ) -> Option<[u32; 4]> {
        let native = [output.texture().width(), output.texture().height()];
        if self.size[0] >= native[0]
            || self.size[1] >= native[1]
            || frame.post.transparent_background
            || focus.is_empty()
            || self.geometry.bounds.len() != frame.objects.len()
            || self.forward_group.is_none()
        {
            return None;
        }
        let rect = projected_rect(
            assets,
            frame.view_projection,
            frame.objects.get(focus.clone())?.iter(),
            native,
            PAD,
        )?;
        let region = Region::new(
            rect,
            native,
            frame.post.anti_aliasing,
            self.detail.as_ref().map(|pass| pass.scale),
            gpu.device.limits().max_texture_dimension_2d,
        )?;
        let [x, y, width, height] = rect;
        let size = [width * region.scale, height * region.scale];
        // Use the original projection, without the temporal jitter of the
        // low-resolution view. Moving the crop only shifts whole pixels.
        let local = PbrFrame {
            view_projection: region.projection(native) * frame.view_projection,
            clear: wgpu::Color {
                a: 1.0,
                ..frame.clear
            },
            viewport: size.map(|n| n as f32),
            ..*frame
        };
        let frustum = Frustum::new(local.view_projection);
        let intersects = |bounds: &Option<MeshBounds>| {
            bounds.is_none_or(|b| frustum.intersects_bounds(b.min, b.max))
        };
        if !self.geometry.bounds[focus.clone()].iter().any(intersects) {
            return None;
        }
        let mut detail = self
            .detail
            .take()
            .unwrap_or_else(|| DetailPass::new(&gpu.device, &self.outline, size));
        detail.scale = region.scale;
        detail.ensure_size(&gpu.device, size);
        detail.queue.prepare(
            &local,
            &self.geometry.bounds,
            &frustum,
            &self.materials,
            false,
        );
        self.surface_pipelines
            .resolve(&gpu.device, &mut self.materials, &detail.queue.pending);
        let contacts = local.active_contacts(true);
        let mut camera =
            CameraUniform::forward(&local, true, self.authored_environment.is_some(), contacts);
        let [nw, nh] = native.map(|n| n as f32);
        camera.screen_uv = [
            width as f32 / nw,
            height as f32 / nh,
            x as f32 / nw,
            y as f32 / nh,
        ];
        camera.focus = [focus.start as u32, focus.end as u32, 0, 0];
        gpu.queue
            .write_buffer(&detail.camera, 0, bytemuck::bytes_of(&camera));
        // Contact shadows need the same pixel grid and projection as their
        // receiver. Sampling the jittered base depth leaves a grid on fabric.
        if contacts.is_some() {
            if detail.contact.is_none() {
                let allocation = detail.depth.target.texture().size();
                let depth =
                    crate::buffers::depth_view(&gpu.device, allocation.width, allocation.height);
                let layout = self.contact_prepass[0].get_bind_group_layout(0);
                let group = Self::contact_group(
                    &gpu.device,
                    &layout,
                    &detail.camera,
                    &self.geometry.joints,
                );
                detail.contact = Some((depth, group));
                detail.group = None;
            }
            let (depth, group) = detail.contact.as_ref().unwrap();
            self.render_contact_prepass(encoder, &local, &detail.queue.visible, depth, group);
        }
        let group = detail.group.get_or_insert_with(|| {
            let depth = detail
                .contact
                .as_ref()
                .map_or(&self.contact_fallback, |(depth, _)| depth);
            self.create_forward_group(gpu, &detail.camera, depth)
        });
        self.forward_pass(
            encoder,
            &local,
            &detail.queue,
            group,
            &detail.color,
            &detail.depth.target,
            true,
            None,
        );
        detail.outline.encode(
            gpu,
            encoder,
            assets,
            &local,
            &detail.queue.visible,
            group,
            &self.geometry.instances,
            &self.meshes,
            &detail.color,
            &detail.depth.sampled,
            size,
            native[1] * region.scale,
        );
        self.post.composite_detail(
            gpu,
            encoder,
            &detail.color,
            &detail.depth.sampled,
            output,
            region,
        );
        self.detail = Some(detail);
        Some(rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skinned_crop_projects_the_joint_boxes_before_their_union() {
        use astrae_assets::model::{ModelMesh, ModelVertex, PbrMaterial};
        let mut assets = Assets::default();
        let mesh = assets.add_model_mesh(ModelMesh {
            vertices: [0, 1]
                .map(|joint| ModelVertex {
                    position: [0.0, 0.0, 0.5],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    joints: [joint, 0, 0, 0],
                    ..Default::default()
                })
                .to_vec(),
            indices: vec![],
            radius: 0.5,
            morph_targets: vec![],
            default_weights: vec![],
        });
        let material = assets.add_pbr_material(PbrMaterial::default());
        let pose = [-0.5, 0.5].map(|v| Mat4::from_translation(Vec3::new(v, v, 0.0)));
        let transform = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_4);
        let model = PbrObject::new(mesh, material, transform);
        let crop = |palette: &[Mat4], projection| {
            let object = model.skinned(palette);
            projected_rect(&assets, projection, std::iter::once(&object), [200; 2], PAD)
        };
        // Both joints are vertically aligned on screen. The enclosing
        // unrotated square would otherwise cover almost the entire display.
        let [x, y, w, h] = crop(&pose, Mat4::IDENTITY).unwrap();
        assert!(x >= 83 && w <= 34 && y <= 14 && h >= 172);
        assert_eq!(crop(&pose[..1], Mat4::IDENTITY), Some([0, 0, 200, 200]));
        assert_eq!(crop(&pose, Mat4::ZERO), Some([0, 0, 200, 200]));
    }

    #[test]
    fn crop_preserves_projected_depth_and_physical_pixel_centres() {
        let size = [2560, 1528];
        let region =
            Region::new([1473, 491, 183, 329], size, AntiAliasing::Smaa, None, 4096).unwrap();
        let crop = region.projection(size);
        for w in [1.0, 6.7] {
            for (x, y) in [(0.5, 0.5), (182.5, 328.5), (93.5, 117.5)] {
                let full = glam::Vec4::new(
                    (1473.0 + x) / 1280.0 - 1.0,
                    1.0 - (491.0 + y) / 764.0,
                    0.76,
                    1.0,
                ) * w;
                let local = crop * full;
                assert_eq!((local.z, local.w), (full.z, full.w));
                assert!(((local.x / w + 1.0) * 91.5 - x).abs() < 0.001);
                assert!(((1.0 - local.y / w) * 164.5 - y).abs() < 0.001);
            }
        }
    }

    #[test]
    fn supersampling_has_a_dead_band_and_respects_the_device_and_aa_mode() {
        let scale = |w, previous, aa, limit| {
            Region::new([0, 0, w, 100], [1000; 2], aa, previous, limit)
                .unwrap()
                .scale
        };
        assert_eq!(scale(200, None, AntiAliasing::Smaa, 4096), 2);
        assert_eq!(scale(201, Some(2), AntiAliasing::Smaa, 4096), 1);
        assert_eq!(scale(190, Some(1), AntiAliasing::Smaa, 4096), 1);
        assert_eq!(scale(180, Some(1), AntiAliasing::Taa, 4096), 2);
        assert_eq!(scale(180, None, AntiAliasing::Smaa, 256), 1);
        assert_eq!(scale(180, None, AntiAliasing::Off, 4096), 1);
    }

    #[test]
    fn large_or_empty_crops_fade_out_before_the_fill_limit() {
        let opacity = |w| {
            Region::new([0, 0, w, 200], [1000, 1000], AntiAliasing::Taa, None, 4096)
                .map(|region| region.opacity)
        };
        assert_eq!(opacity(0), None);
        assert!((opacity(300).unwrap() - 1.0).abs() < 0.0001);
        assert!((opacity(350).unwrap() - 0.5).abs() < 0.0001);
        assert_eq!(opacity(400), None);
        assert_eq!(opacity(500), None);
    }
}
