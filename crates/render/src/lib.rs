mod buffers;
mod environment;
mod frustum;
mod gpu;
pub mod hdri;
mod measurement;
pub mod pbr;
mod post;
mod prepare;
mod renderer;
mod scene_materials;
mod skin_highlight;
mod smaa;
mod taa;

pub use environment::{EnvironmentCube, EnvironmentMaps};
pub use gpu::{Gpu, platform_instance, vulkan_instance};
pub use measurement::{Capture, Timestamps};
pub use pbr::{
    AntiAliasing, ContactShadows, Indent, Light, LightKind, MotionId, PaperMotion, PbrFrame,
    PbrObject, PbrRenderer, PostProcess, Tonemap,
};
pub use prepare::{Frame, FrameStats, RenderObject, RenderOptions};
pub use renderer::{EditorShading, Renderer};

pub const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.025,
    g: 0.037,
    b: 0.061,
    a: 1.0,
};
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const VERTEX_LAYOUT: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
const INSTANCE_LAYOUT: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4
];
const INSTANCE_BYTES: u64 = size_of::<[[f32; 4]; 4]>() as u64;

pub use scene_materials::SceneMaterials;
pub use skin_highlight::SkinHighlight;
