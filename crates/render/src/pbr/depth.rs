//! The forward pass writes depth and a per-pixel stencil. Post-processing
//! and the editor's selection outline sample only the depth aspect.

pub(super) const FORWARD_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
pub(super) struct ForwardDepth {
    pub target: wgpu::TextureView,
    pub sampled: wgpu::TextureView,
}

impl ForwardDepth {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR forward depth and stencil"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORWARD_DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Self {
            target: texture.create_view(&Default::default()),
            sampled: texture.create_view(&wgpu::TextureViewDescriptor {
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            }),
        }
    }
}

use astrae_assets::materials::{Material3d, StencilCompare, StencilMode};

#[derive(Default, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Stencil {
    compare: StencilCompare,
    write: bool,
    behind: bool,
}

impl Stencil {
    pub fn for_surface(m: &Material3d) -> Self {
        match m.stencil {
            StencilMode::Disabled => Self::default(),
            StencilMode::Outline | StencilMode::Xray => Self {
                write: true,
                ..Default::default()
            },
            StencilMode::Custom => Self {
                compare: if m.stencil_read {
                    m.stencil_compare
                } else {
                    StencilCompare::Always
                },
                write: m.stencil_write,
                behind: m.stencil_depth_fail,
            },
        }
    }

    pub fn silhouette() -> Self {
        Self {
            compare: StencilCompare::NotEqual,
            ..Default::default()
        }
    }

    pub fn state(self) -> wgpu::StencilState {
        use wgpu::{CompareFunction as C, StencilOperation as O};
        let compare = match self.compare {
            StencilCompare::Always => C::Always,
            StencilCompare::Equal => C::Equal,
            StencilCompare::NotEqual => C::NotEqual,
            StencilCompare::Less => C::Less,
            StencilCompare::LessEqual => C::LessEqual,
            StencilCompare::Greater => C::Greater,
            StencilCompare::GreaterEqual => C::GreaterEqual,
        };
        let face = wgpu::StencilFaceState {
            compare,
            fail_op: O::Keep,
            depth_fail_op: if self.behind { O::Replace } else { O::Keep },
            pass_op: if self.write { O::Replace } else { O::Keep },
        };
        wgpu::StencilState {
            front: face,
            back: face,
            read_mask: 0xff,
            write_mask: if self.write || self.behind { 0xff } else { 0 },
        }
    }
}
