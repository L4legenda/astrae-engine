//! Small, self-contained glTF 2.0 writer for browser-created meshes. The
//! editable document references the same BIN chunk as the runtime model.
use super::pair;
use anyhow::{Result, ensure};
use glam::{Vec2, Vec3};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub mod import;
pub mod primitives;
pub mod reference;

#[derive(Clone, Copy)]
pub struct Vertex {
    pub point: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
}

pub struct Part {
    pub name: String,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub color: [f32; 4],
    pub metal: f32,
    pub rough: f32,
    pub texture: Option<usize>,
    pub double_sided: bool,
    unlit: bool,
    transparent: bool,
    paint: Option<import::paint::Surface>,
}

impl Part {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            vertices: vec![],
            indices: vec![],
            color: [0.72, 0.74, 0.78, 1.],
            metal: 0.,
            rough: 0.75,
            texture: None,
            double_sided: true,
            paint: None,
            unlit: false,
            transparent: false,
        }
    }

    fn vertex(&mut self, point: Vec3, normal: Vec3, uv: Vec2) -> u32 {
        let id = self.vertices.len() as u32;
        self.vertices.push(Vertex { point, normal, uv });
        id
    }

    /// Orient procedural triangles toward the surface normals. At poles one
    /// triangle of a parametric quad can collapse; don't export that face.
    fn face(&mut self, a: u32, b: u32, c: u32) {
        let [p, q, r] = [a, b, c].map(|i| self.vertices[i as usize]);
        let n = (q.point - p.point).cross(r.point - p.point);
        if n.length_squared() <= 1e-30 {
            return;
        }
        self.indices
            .extend(if n.dot(p.normal + q.normal + r.normal) < 0. {
                [a, c, b]
            } else {
                [a, b, c]
            });
    }
}

#[derive(Default)]
pub struct Model {
    pub parts: Vec<Part>,
    pub images: Vec<Vec<u8>>,
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct Buffer {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Buffer {
    fn align(&mut self) {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
    }

    fn view(&mut self, bytes: &[u8]) -> usize {
        self.align();
        let index = self.views.len();
        self.views
            .push(json!({"buffer":0,"byteOffset":self.bin.len(),"byteLength":bytes.len()}));
        self.bin.extend_from_slice(bytes);
        index
    }

    fn accessor(&mut self, bytes: &[u8], ty: &str, count: usize) -> usize {
        let view = self.view(bytes);
        let index = self.accessors.len();
        let component = if ty == "SCALAR" { 5125 } else { 5126 };
        self.accessors
            .push(json!({"bufferView":view,"componentType":component,"count":count,"type":ty}));
        index
    }
}

fn chunk(output: &mut Vec<u8>, tag: &[u8; 4], bytes: &[u8]) {
    output.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    output.extend_from_slice(tag);
    output.extend_from_slice(bytes);
}

impl Model {
    pub fn publish(&self, root: &Path, relative: &Path, allow_suffix: bool) -> Result<PathBuf> {
        let (game, edit) = self.encode()?;
        pair::publish(root, relative, &game, &edit, allow_suffix.then_some(0))
    }

    pub fn encode(&self) -> Result<(Vec<u8>, Vec<u8>)> {
        ensure!(!self.parts.is_empty(), "В модели нет полигонов");
        let mut buf = Buffer::default();
        let mut materials = vec![];
        let mut nodes = vec![];
        let mut meshes = vec![];
        let mut count = 0usize;
        for (index, part) in self.parts.iter().enumerate() {
            ensure!(
                part.color
                    .iter()
                    .copied()
                    .chain([part.metal, part.rough])
                    .all(|v| (0.0..=1.0).contains(&v)),
                "Некорректные параметры материала"
            );
            let n = part.vertices.len();
            count += part.indices.len();
            ensure!(
                n > 0
                    && n <= 2_000_000
                    && count <= 2_000_000
                    && !part.indices.is_empty()
                    && part.indices.len().is_multiple_of(3)
                    && part.indices.iter().all(|&i| (i as usize) < n),
                "Некорректная или слишком большая сетка"
            );
            let mut positions = Vec::with_capacity(n * 12);
            let mut normals = Vec::with_capacity(n * 12);
            let mut uvs = Vec::with_capacity(n * 8);
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = Vec3::splat(f32::NEG_INFINITY);
            for v in &part.vertices {
                ensure!(
                    v.point.is_finite() && v.normal.is_finite() && v.uv.is_finite(),
                    "Повреждены вершины модели"
                );
                min = min.min(v.point);
                max = max.max(v.point);
                for p in v.point.to_array() {
                    positions.extend_from_slice(&p.to_le_bytes());
                }
                for p in v.normal.try_normalize().unwrap_or(Vec3::Y).to_array() {
                    normals.extend_from_slice(&p.to_le_bytes());
                }
                for p in v.uv.to_array() {
                    uvs.extend_from_slice(&p.to_le_bytes());
                }
            }
            let pos = buf.accessor(&positions, "VEC3", n);
            buf.accessors[pos]["min"] = json!(min.to_array());
            buf.accessors[pos]["max"] = json!(max.to_array());
            let normal = buf.accessor(&normals, "VEC3", n);
            let uv = buf.accessor(&uvs, "VEC2", n);
            let indices: Vec<_> = part.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
            let indices = buf.accessor(&indices, "SCALAR", part.indices.len());
            let mut pbr = json!({"baseColorFactor":part.color,"metallicFactor":part.metal,"roughnessFactor":part.rough});
            if let Some(image) = part.texture {
                ensure!(image < self.images.len(), "Текстура отсутствует");
                pbr["baseColorTexture"] = json!({"index":image});
            }
            let mut material = json!({"name":part.name,"doubleSided":part.double_sided,"pbrMetallicRoughness":pbr});
            if part.color[3] < 1. || part.transparent {
                material["alphaMode"] = json!("BLEND");
            }
            if part.unlit {
                material["extensions"] = json!({"KHR_materials_unlit":{}});
            }
            if let Some(surface) = &part.paint {
                surface.material(&mut material);
            }
            materials.push(material);
            nodes.push(json!({"mesh":index,"name":part.name}));
            meshes.push(
                json!({"name":part.name,"primitives":[{"mode":4,"material":index,"indices":indices,
                "attributes":{"POSITION":pos,"NORMAL":normal,"TEXCOORD_0":uv}}]}),
            );
        }
        let mut document = json!({"asset":{"version":"2.0","generator":"Astrae"},
            "scene":0,"scenes":[{"nodes":(0..nodes.len()).collect::<Vec<_>>()}],
            "nodes":nodes,"meshes":meshes,"materials":materials});
        if self.parts.iter().any(|p| p.unlit) {
            document["extensionsUsed"] = json!(["KHR_materials_unlit"]);
        }
        if !self.images.is_empty() {
            let mut images = vec![];
            let mut textures = vec![];
            for png in &self.images {
                ensure!(
                    buf.bin.len() + png.len() <= pair::LIMIT,
                    "Текстуры модели превышают 512 МБ"
                );
                textures.push(json!({"source":images.len()}));
                images.push(json!({"mimeType":"image/png","bufferView":buf.view(png)}));
            }
            document["images"] = json!(images);
            document["textures"] = json!(textures);
        }
        buf.align();
        document["buffers"] = json!([{"byteLength":buf.bin.len()}]);
        document["bufferViews"] = Value::Array(buf.views);
        document["accessors"] = Value::Array(buf.accessors);
        let mut bytes = serde_json::to_vec(&document)?;
        bytes.resize(bytes.len().next_multiple_of(4), b' ');
        let length = 28 + bytes.len() + buf.bin.len();
        ensure!(
            length <= pair::LIMIT,
            "Преобразованная модель превышает 512 МБ"
        );
        let mut game = Vec::with_capacity(length);
        game.extend_from_slice(b"glTF");
        game.extend_from_slice(&2u32.to_le_bytes());
        game.extend_from_slice(&(length as u32).to_le_bytes());
        chunk(&mut game, b"JSON", &bytes);
        chunk(&mut game, b"BIN\0", &buf.bin);
        let bin_len = buf.bin.len();
        drop(buf.bin);
        let mut extra = Vec::new();
        for (index, part) in self.parts.iter().enumerate() {
            if let Some(surface) = &part.paint {
                surface.encode(&mut document, index, bin_len, &mut extra)?;
            }
        }
        document["buffers"][0]["byteLength"] = json!(bin_len + extra.len());
        let edit = pair::encode(&game, document, bin_len, &extra)?;
        Ok((game, edit))
    }
}
