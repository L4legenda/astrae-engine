//! Import cached Substance Painter output independently of the editable fills.
//! A cache is a flattened result, so restored layers in its folder start hidden.
use super::*;
use std::collections::BTreeMap;
use subcraft_spp::{
    FileReader,
    document::{
        ActionKind, LayerInfo, LayerKind, SourceInfo, TextureSetInfo, channel_bits as bits,
    },
    images,
};

const CHANNELS: [(u64, &str); 7] = [
    (bits::BASE_COLOR, "цвет"),
    (bits::ROUGHNESS, "шероховатость"),
    (bits::METALLIC, "металличность"),
    (bits::HEIGHT, "высота"),
    (bits::OPACITY, "непрозрачность"),
    (bits::EMISSIVE, "свечение"),
    (bits::NORMAL, "нормали"),
];

fn rgba(ch: usize, data: &[f32], linear: bool) -> [u8; 4] {
    let value = |i: usize| data.get(i).copied().unwrap_or(data[0]);
    let rgb = match ch {
        0 | 5 | 6 => [value(0), value(1), value(2)].map(|v| {
            byte(if linear && ch != 6 {
                if v <= 0.0031308 {
                    12.92 * v
                } else {
                    1.055 * v.powf(1. / 2.4) - 0.055
                }
            } else {
                v
            })
        }),
        3 => [byte(0.5 + value(0) * 0.5); 3],
        _ => [byte(value(0)); 3],
    };
    [rgb[0], rgb[1], rgb[2], 255]
}

fn map(
    src: &images::Plane,
    ch: usize,
    size: u32,
    cache: bool,
    budget: &mut Budget,
) -> Result<Plane> {
    ensure!(
        src.width > 0
            && src.height > 0
            && src.components > 0
            && (src.width as usize)
                .checked_mul(src.height as usize)
                .and_then(|n| n.checked_mul(src.components))
                == Some(src.data.len()),
        "Повреждена карта SPP"
    );
    budget.plane(size)?;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        let row = y * src.height / size;
        // Cache surfaces are in OpenGL row order. Embedded bitmaps are top-down.
        let sy = if cache { src.height - 1 - row } else { row };
        for x in 0..size {
            pixels.extend(rgba(ch, src.pixel(x * src.width / size, sy), false));
        }
    }
    Ok(Plane::Bitmap(pixels))
}

struct Painter<'a> {
    file: &'a mut FileReader,
    notes: &'a mut Vec<String>,
    budget: &'a mut Budget,
    size: u32,
}

impl Painter<'_> {
    fn sources(&mut self, layer: &mut Layer, sources: &[SourceInfo], enabled: u64) -> Result<()> {
        for source in sources {
            for (ch, (bits, label)) in CHANNELS.iter().copied().enumerate() {
                if source.channels() & enabled & bits == 0 {
                    continue;
                }
                let plane = match source {
                    SourceInfo::Uniform { color, .. } => Plane::Flat(rgba(ch, color, true)),
                    SourceInfo::Bitmap { url, .. } => match self.file.bitmap(url, self.size) {
                        Ok(Some(image)) => map(&image, ch, self.size, false, self.budget)?,
                        _ => {
                            self.notes.push(format!(
                                "«{}» · недоступно изображение «{label}»",
                                layer.name
                            ));
                            continue;
                        }
                    },
                    _ => {
                        self.notes.push(format!("«{}» · процедурный источник «{label}» доступен только при наличии кэша",layer.name));
                        continue;
                    }
                };
                layer.channels[ch] = Some(plane);
            }
        }
        Ok(())
    }

    fn restore(&mut self, src: &[LayerInfo], depth: usize, layers: &mut Vec<Layer>) -> Result<()> {
        for entry in src {
            ensure!(
                depth <= 8 && layers.len() < 255,
                "Слишком много слоёв или уровней в проекте SPP"
            );
            let kind = match entry.kind {
                LayerKind::Group => "Folder",
                LayerKind::Fill => "Fill",
                _ => "Paint",
            };
            let mut layer = Layer::new(&entry.name, kind);
            layer.depth = depth;
            layer.visible = entry.visible;
            if let Some(&(_, _, opacity)) = entry.blends.first() {
                layer.opacity = opacity.clamp(0., 1.);
            }
            if kind == "Folder" {
                self.restore(&entry.children, depth + 1, layers)?;
            } else {
                self.sources(&mut layer, &entry.sources, u64::MAX)?;
                if entry.sources.is_empty() {
                    for action in entry.content.iter().filter(|a| a.enabled) {
                        if let ActionKind::Fill { sources, .. } = &action.kind {
                            self.sources(&mut layer, sources, action.channels)?;
                        }
                    }
                }
            }
            if entry.has_mask && entry.mask_enabled {
                let v = if entry.mask_initial_white { 255 } else { 0 };
                layer.mask = Some(Plane::Flat([v, 0, 0, 255]));
                for action in entry.mask.iter().filter(|a| a.enabled) {
                    if let ActionKind::Fill { sources, .. } = &action.kind {
                        match sources.first() {
                            Some(SourceInfo::Uniform { color, .. }) => {
                                layer.mask = Some(Plane::Flat([byte(color[0]), 0, 0, 255]))
                            }
                            Some(SourceInfo::Bitmap { url, .. }) => {
                                if let Ok(Some(src)) = self.file.bitmap(url, self.size) {
                                    layer.mask = Some(map(&src, 1, self.size, false, self.budget)?);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            if entry.strokes > 0
                || entry
                    .mask
                    .iter()
                    .chain(&entry.content)
                    .any(|a| a.enabled && !matches!(a.kind, ActionKind::Fill { .. }))
                || entry.mesh_filter.is_some()
                || entry.uv_filter.is_some()
                || entry.blends.iter().any(|b| b.1 != 0)
            {
                self.notes.push(format!(
                    "«{}» · специальные эффекты, мазки и маски восстановлены частично",
                    entry.name
                ));
            }
            layers.push(layer);
        }
        Ok(())
    }

    fn stack(&mut self, set: &TextureSetInfo, tile: Option<[u32; 2]>) -> Result<Stack> {
        let mut result = Layer::new("Результат Substance Painter", "Paint");
        for (ch, (flag, label)) in CHANNELS.iter().copied().enumerate() {
            let cached = if let Some(tile) = tile {
                self.file.tile_channel(set, tile, flag, self.size)
            } else {
                self.file.channel(set, flag, self.size)
            };
            match cached {
                Ok(Some(img)) => {
                    result.channels[ch] = Some(map(&img.plane, ch, self.size, true, self.budget)?)
                }
                Ok(None) if !set.channels.iter().any(|channel| channel.bits == flag) => {}
                _ => self
                    .notes
                    .push(format!("{} · в кэше нет карты «{label}»", set.name)),
            }
        }
        let cached = result.channels.iter().any(Option::is_some);
        let mut layers = vec![];
        if cached {
            layers.push(result);
        }
        if !set.layers.is_empty() {
            self.restore(&set.layers, 1, &mut layers)?;
            let mut folder = Layer::new("Слои Substance Painter", "Folder");
            folder.visible = !cached;
            folder.collapsed = cached;
            layers.push(folder);
        }
        if layers.is_empty() {
            self.notes
                .push(format!("{} · нет слоёв или карт текстур", set.name));
        }
        let selected = if cached {
            0
        } else {
            layers.len().saturating_sub(1)
        };
        Ok(Stack {
            size: self.size,
            base: BASE,
            layers,
            selected,
            tile: tile.map(|[x, y]| 1001 + 10 * y + x),
        })
    }
}

pub(in crate::files::model::import) fn spp(path: &Path) -> Result<Model> {
    let mut file = FileReader::open(path)?;
    let project = file.project()?;
    let (meshes, names) = file.meshes()?;
    let mut model = Model::default();
    let mut groups = BTreeMap::new();
    let mut total = 0usize;
    let mut assigned = BTreeSet::new();
    for mesh in meshes {
        let slot = mesh.material as usize;
        let material = names.get(slot);
        let set = material
            .and_then(|name| project.texture_sets.iter().find(|set| &set.name == name))
            .or_else(|| {
                if material.is_none() {
                    project.texture_sets.get(slot)
                } else {
                    None
                }
            })
            .or_else(|| (project.texture_sets.len() == 1).then(|| &project.texture_sets[0]));
        let name = set
            .map(|s| s.name.as_str())
            .or_else(|| material.map(String::as_str))
            .unwrap_or(&mesh.name);
        if let Some(set) = set {
            assigned.insert(set.uid);
        } else {
            model
                .warnings
                .push(format!("«{name}» · нет набора текстур"));
        }
        let mut remap = HashMap::new();
        total += mesh.triangles.len() * 3;
        ensure!(total <= 2_000_000, "В SPP более 2 млн углов");
        for face in mesh.triangles {
            let uvs = face.map(|id| {
                mesh.uvs
                    .get(id as usize)
                    .map_or(Vec2::ZERO, |p| Vec2::new(p.x, p.y))
            });
            let tile = if let Some(set) = set.filter(|s| s.use_uv_tiles) {
                let center = (uvs[0] + uvs[1] + uvs[2]) / 3.;
                let xy = [center.x.floor() as u32, center.y.floor() as u32];
                let valid = xy[0] < 10
                    && xy[1] < 100
                    && uvs.iter().all(|uv| {
                        let delta = *uv - Vec2::new(xy[0] as f32, xy[1] as f32);
                        delta.min_element() >= -0.0001 && delta.max_element() <= 1.0001
                    })
                    && (set.uv_tiles.is_empty() || set.uv_tiles.iter().any(|t| t.indices == xy));
                valid.then_some(xy)
            } else {
                None
            };
            let (part, _) = groups
                .entry((slot, tile))
                .or_insert_with(|| (Part::new(name), set));
            let mut ids = [0; 3];
            for (i, id) in face.into_iter().enumerate() {
                let p = mesh
                    .positions
                    .get(id as usize)
                    .context("Индекс вершины SPP вне сетки")?;
                let n = mesh
                    .normals
                    .get(id as usize)
                    .map_or(Vec3::ZERO, |n| Vec3::from_array(n.to_array()));
                let [x, y] = tile.unwrap_or([0; 2]);
                let uv = uvs[i] - Vec2::new(x as f32, y as f32);
                ids[i] = *remap.entry((tile, id)).or_insert_with(|| {
                    part.vertex(
                        Vec3::from_array(p.to_array()),
                        n,
                        Vec2::new(uv.x, 1. - uv.y),
                    )
                });
            }
            part.face(ids[0], ids[1], ids[2]);
        }
    }
    ensure!(groups.len() <= 1024, "Слишком много материалов SPP");
    if assigned.len() != project.texture_sets.len() {
        model.warnings.push(format!(
            "Наборов текстур без сетки · {}",
            project.texture_sets.len() - assigned.len()
        ));
    }
    let mut budget = Budget::default();
    for ((_, tile), (mut part, set)) in groups {
        if part.indices.is_empty() {
            continue;
        }
        if let Some(set) = set {
            let [w, h] = tile
                .and_then(|t| {
                    set.uv_tiles
                        .iter()
                        .find(|u| u.indices == t)?
                        .resolution_log2
                })
                .unwrap_or([set.width_log2, set.height_log2]);
            let mut size = 1u32 << w.max(h).clamp(7, 12);
            while size > 128 && (size * size) as usize * 4 * 14 > budget.remaining {
                size /= 2;
            }
            if (size.ilog2() as i32) < w.max(h) {
                model.warnings.push(format!(
                    "«{}» · карты уменьшены до {size} × {size}",
                    set.name
                ));
            }
            if set.use_uv_tiles && tile.is_none() {
                model
                    .warnings
                    .push(format!("«{}» · есть грани вне плиток UDIM", set.name));
            } else {
                let mut reader = Painter {
                    file: &mut file,
                    notes: &mut model.warnings,
                    budget: &mut budget,
                    size,
                };
                let stack = reader.stack(set, tile)?;
                if !stack.layers.is_empty() {
                    attach(&mut model, &mut part, &stack, &mut budget)?;
                }
            }
        }
        model.parts.push(part);
    }
    ensure!(!model.parts.is_empty(), "В проекте SPP нет сетки");
    Ok(model)
}
