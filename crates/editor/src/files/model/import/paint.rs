//! Material Painter and Substance Painter both produce standard glTF textures
//! and a Bevy-compatible layer stack. Only the latter goes into .editdata.
use super::*;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

mod mpp;
mod spp;
pub(super) use mpp::mpp;
pub(super) use spp::spp;

const BASE: [[u8; 4]; 8] = [
    [184, 189, 199, 255],
    [191, 191, 191, 255],
    [0, 0, 0, 255],
    [128, 128, 128, 255],
    [255; 4],
    [0, 0, 0, 255],
    [128, 128, 255, 255],
    [128, 128, 128, 255],
];

fn byte(v: f32) -> u8 {
    (v.clamp(0., 1.) * 255.).round() as u8
}

fn png(size: u32, raw: &[u8]) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    PngEncoder::new(&mut bytes).write_image(raw, size, size, ExtendedColorType::Rgba8)?;
    Ok(bytes)
}

enum Plane {
    Flat([u8; 4]),
    Bitmap(Vec<u8>),
}

impl Plane {
    fn pixel(&self, i: usize) -> &[u8] {
        match self {
            Self::Flat(p) => p,
            Self::Bitmap(p) => &p[4 * i..4 * i + 4],
        }
    }
}

struct Layer {
    name: String,
    kind: &'static str,
    visible: bool,
    opacity: f32,
    depth: usize,
    blend: &'static str,
    graph_id: Option<u64>,
    collapsed: bool,
    channels: [Option<Plane>; 8],
    mask: Option<Plane>,
}

impl Layer {
    fn new(name: &str, kind: &'static str) -> Self {
        Self {
            name: name.into(),
            kind,
            visible: true,
            opacity: 1.,
            depth: 0,
            blend: "Normal",
            graph_id: None,
            collapsed: false,
            channels: Default::default(),
            mask: None,
        }
    }
    fn factor(&self, i: usize) -> f32 {
        if !self.visible {
            return 0.;
        }
        self.opacity
            * self
                .mask
                .as_ref()
                .map_or(1., |m| m.pixel(i)[0] as f32 / 255.)
    }
}

// Stack order is bottom to top, with each folder following its children.
struct Stack {
    size: u32,
    base: [[u8; 4]; 8],
    layers: Vec<Layer>,
    selected: usize,
    tile: Option<u32>,
}

impl Stack {
    fn composite(&self, ch: usize) -> Vec<u8> {
        let size = self.size;
        let layers = &self.layers;
        let pixels = (size * size) as usize;
        let mut parents = Vec::<&Layer>::new();
        let mut ops = vec![];
        for layer in layers.iter().rev() {
            parents.truncate(layer.depth);
            if layer.kind == "Folder" {
                parents.push(layer);
            } else if layer.visible
                && layer.opacity > 0.
                && parents.iter().all(|p| p.visible && p.opacity > 0.)
                && let Some(plane) = layer.channels[ch].as_ref()
            {
                ops.push((layer, plane, parents.clone()));
            }
        }
        // Constant fills and their masks need just one blend, even at 4K.
        let flat_mask = |layer: &Layer| !matches!(&layer.mask, Some(Plane::Bitmap(_)));
        let flat = ops.iter().all(|(layer, plane, parents)| {
            matches!(plane, Plane::Flat(_))
                && flat_mask(layer)
                && parents.iter().all(|p| flat_mask(p))
        });
        let mut color = self.base[ch].repeat(if flat { 1 } else { pixels });
        for (layer, plane, parents) in ops.into_iter().rev() {
            for (index, p) in color.chunks_exact_mut(4).enumerate() {
                let q = plane.pixel(index);
                let mut weight = layer.factor(index) * q[3] as f32 / 255.;
                for folder in &parents {
                    weight *= folder.factor(index);
                }
                if weight == 0. {
                    continue;
                }
                for c in 0..3 {
                    let a = p[c] as f32 / 255.;
                    let b = q[c] as f32 / 255.;
                    let v = match layer.blend {
                        "Multiply" => a * b,
                        "Screen" => 1. - (1. - a) * (1. - b),
                        "Overlay" if a < 0.5 => 2. * a * b,
                        "Overlay" => 1. - 2. * (1. - a) * (1. - b),
                        "AddHeight" if ch == 3 => a + b - 0.5,
                        "Add" | "AddHeight" => a + b,
                        "Subtract" => a - b,
                        "Lighten" => a.max(b),
                        "Darken" => a.min(b),
                        _ => b,
                    };
                    p[c] = byte(a + (v.clamp(0., 1.) - a) * weight);
                }
            }
        }
        if flat { color.repeat(pixels) } else { color }
    }
}

/// Local PNG IDs are rebased onto the end of the game's bufferViews on export.
pub(in crate::files::model) struct Surface {
    data: Value,
    planes: Vec<Vec<u8>>,
    mr: Option<usize>,
    normal: Option<usize>,
    emission: Option<usize>,
    transparent: bool,
    tile: Option<u32>,
}

// Compressed flat maps are tiny on disk but may expand to millions of
// pixels each. Bound total expansion separately from resident memory.
struct Budget {
    remaining: usize,
    pixels: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            remaining: 512 << 20,
            pixels: 1 << 30,
        }
    }
}

impl Budget {
    fn reserve(&mut self, amount: usize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(amount)
            .context("Проект превышает лимит памяти для текстур")?;
        Ok(())
    }
    fn plane(&mut self, size: u32) -> Result<()> {
        self.reserve(size as usize * size as usize * 4)
    }
}

fn attach(model: &mut Model, part: &mut Part, stack: &Stack, budget: &mut Budget) -> Result<()> {
    let (size, layers, selected, tile) = (stack.size, &stack.layers, stack.selected, stack.tile);
    ensure!(
        (16..=4096).contains(&size) && layers.len() <= 256,
        "Недопустимый размер или число слоёв"
    );
    let mut planes = stack.base.len() as u64;
    for layer in layers {
        ensure!(layer.opacity.is_finite(), "Неверная непрозрачность слоя");
        planes += layer.channels.iter().flatten().count() as u64 + u64::from(layer.mask.is_some());
    }
    budget.pixels = budget
        .pixels
        .checked_sub(planes * u64::from(size).pow(2))
        .context("Слишком много карт высокого разрешения. Уменьшите разрешение или число слоёв")?;
    let mut views = vec![];
    let mut flats = HashMap::new();
    let mut plane = |p: &Plane| -> Result<usize> {
        let i = views.len();
        let bytes = match p {
            Plane::Flat(color) => {
                if let Some(&index) = flats.get(color) {
                    return Ok(index);
                }
                flats.insert(*color, i);
                png(size, &color.repeat((size * size) as usize))?
            }
            Plane::Bitmap(px) => png(size, px)?,
        };
        budget.reserve(bytes.len())?;
        views.push(bytes);
        Ok(i)
    };
    let base = stack
        .base
        .into_iter()
        .map(|color| plane(&Plane::Flat(color)))
        .collect::<Result<Vec<_>>>()?;
    let mut rows = vec![];
    for layer in layers {
        let channels = layer
            .channels
            .iter()
            .map(|p| p.as_ref().map(&mut plane).transpose())
            .collect::<Result<Vec<_>>>()?;
        let mask = layer.mask.as_ref().map(&mut plane).transpose()?;
        rows.push(json!({"name":layer.name,"kind":layer.kind,"visible":layer.visible,"opacity":layer.opacity*100.,
            "depth":layer.depth,"blend":layer.blend,"graph_id":layer.graph_id,"collapsed":layer.collapsed,
            "mask":mask,"channels":channels}));
    }
    let data = json!({"version":1,"size":size,"base":base,"layers":rows,
        "selected":selected.min(rows.len().saturating_sub(1)),"material":{"name":part.name,"doubleSided":true,
            "pbrMetallicRoughness":{"baseColorFactor":part.color,"metallicFactor":part.metal,"roughnessFactor":part.rough}}});
    let has = |ch: usize| layers.iter().any(|l| l.channels[ch].is_some());
    let mut add = |pixels: Vec<u8>| -> Result<usize> {
        let bytes = png(size, &pixels)?;
        budget.reserve(bytes.len())?;
        model.images.push(bytes);
        Ok(model.images.len() - 1)
    };
    let mut color = stack.composite(0);
    let mut transparent = false;
    if has(4) {
        for (pixel, alpha) in color
            .chunks_exact_mut(4)
            .zip(stack.composite(4).chunks_exact(4))
        {
            pixel[3] = alpha[0];
            transparent |= pixel[3] < 255;
        }
    }
    part.texture = Some(add(color)?);
    part.color = [1.; 4];
    let mr = if has(1) || has(2) {
        let mut rm = stack.composite(1);
        for (rough, metal) in rm
            .chunks_exact_mut(4)
            .zip(stack.composite(2).chunks_exact(4))
        {
            rough.copy_from_slice(&[255, rough[0], metal[0], 255]);
        }
        part.metal = 1.;
        part.rough = 1.;
        Some(add(rm)?)
    } else {
        None
    };
    let normal = has(6).then(|| add(stack.composite(6))).transpose()?;
    let emission = has(5).then(|| add(stack.composite(5))).transpose()?;
    part.paint = Some(Surface {
        planes: views,
        data,
        mr,
        normal,
        emission,
        transparent,
        tile,
    });
    Ok(())
}

impl Surface {
    pub(in crate::files::model) fn material(&self, mat: &mut Value) {
        if let Some(i) = self.mr {
            mat["pbrMetallicRoughness"]["metallicRoughnessTexture"] = json!({"index":i});
        }
        if let Some(i) = self.emission {
            mat["emissiveTexture"] = json!({"index":i});
            mat["emissiveFactor"] = json!([1., 1., 1.]);
        }
        if let Some(i) = self.normal {
            mat["normalTexture"] = json!({"index":i});
        }
        if let Some(tile) = self.tile {
            mat["extras"]["bevy_editor_udim"] = json!(tile);
        }
        if self.transparent {
            mat["alphaMode"] = json!("BLEND");
        }
    }

    pub(in crate::files::model) fn encode(
        &self,
        doc: &mut Value,
        index: usize,
        shared: usize,
        extra: &mut Vec<u8>,
    ) -> Result<()> {
        let views = doc["bufferViews"]
            .as_array_mut()
            .context("Нет буферов модели")?;
        let first = views.len();
        for png in &self.planes {
            extra.resize(extra.len().next_multiple_of(4), 0);
            let start = shared + extra.len();
            ensure!(
                start + png.len() <= pair::LIMIT,
                "Слишком большой буфер модели"
            );
            views.push(json!({"buffer":0,"byteOffset":start,"byteLength":png.len()}));
            extra.extend_from_slice(png);
        }
        extra.resize(extra.len().next_multiple_of(4), 0);
        let mut data = self.data.clone();
        let rebase = |v: &mut Value| {
            if let Some(i) = v.as_u64() {
                *v = json!(first + i as usize)
            }
        };
        for view in data["base"].as_array_mut().unwrap() {
            rebase(view);
        }
        for row in data["layers"].as_array_mut().unwrap() {
            for view in row["channels"].as_array_mut().unwrap() {
                rebase(view);
            }
            rebase(&mut row["mask"]);
        }
        doc["meshes"][index]["primitives"][0]["extras"]["bevy_editor_paint"] = data;
        Ok(())
    }
}
