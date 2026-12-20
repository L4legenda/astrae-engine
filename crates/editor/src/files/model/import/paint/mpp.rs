//! Read MPP v1–3 in place. Decode only referenced blocks, with size checks
//! before allocating the compressed and uncompressed buffers.
use super::*;
use std::io::{BufReader, Read, Seek, SeekFrom};

struct Archive {
    file: BufReader<fs::File>,
    blocks: Vec<(u64, usize)>,
}

fn word(reader: &mut impl Read) -> Result<u64> {
    let mut word = [0; 8];
    reader.read_exact(&mut word)?;
    Ok(u64::from_le_bytes(word))
}

impl Archive {
    fn open(path: &Path) -> Result<(Self, Value)> {
        let mut file = BufReader::new(fs::File::open(path)?);
        let end = file.get_ref().metadata()?.len();
        let mut signature = [0; 8];
        file.read_exact(&mut signature)?;
        ensure!(
            &signature == b"MPPROJ\0\x01" && (24..=2 << 30).contains(&end),
            "Некорректный заголовок или размер MPP"
        );
        let length = word(&mut file)?;
        ensure!(
            length <= 32 << 20 && length <= end - 24,
            "Недопустимый размер описания MPP"
        );
        let mut json = vec![0; length as usize];
        file.read_exact(&mut json)?;
        let manifest: Value = serde_json::from_slice(&json)?;
        ensure!(
            manifest["app"] == "Material Painter"
                && matches!(manifest["version"].as_u64(), Some(1..=3)),
            "Неизвестная версия MPP"
        );
        let count = word(&mut file)?;
        ensure!(
            count <= 100_000 && count <= (end - length - 24) / 12,
            "Некорректное число блоков MPP"
        );
        let mut blocks = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let n = word(&mut file)?;
            let pos = file.stream_position()?;
            ensure!(
                (4..=258 << 20).contains(&n) && n <= end.saturating_sub(pos),
                "Повреждён блок MPP"
            );
            blocks.push((pos, n as usize));
            file.seek(SeekFrom::Start(pos + n))?;
        }
        ensure!(file.stream_position()? == end, "Лишние данные в MPP");
        Ok((Self { file, blocks }, manifest))
    }
    fn read(&mut self, id: &Value, limit: usize) -> Result<Vec<u8>> {
        let (pos, n) = id
            .as_u64()
            .and_then(|i| self.blocks.get(i as usize))
            .copied()
            .context("Блок MPP отсутствует")?;
        self.file.seek(SeekFrom::Start(pos))?;
        let mut length = [0; 4];
        self.file.read_exact(&mut length)?;
        let length = u32::from_le_bytes(length) as usize;
        ensure!(
            length <= limit && n - 4 <= lz4_flex::block::get_maximum_output_size(length),
            "Неверный размер блока MPP"
        );
        let mut data = vec![0; n - 4];
        self.file.read_exact(&mut data)?;
        let mut bytes = vec![0; length];
        ensure!(
            lz4_flex::block::decompress_into(&data, &mut bytes)? == length,
            "Неполный блок MPP"
        );
        Ok(bytes)
    }

    fn texture(
        &mut self,
        row: &Value,
        ch: Option<usize>,
        size: u32,
        budget: &mut Budget,
    ) -> Result<Plane> {
        ensure!(
            row["width"] == size && row["height"] == size,
            "Размер карты MPP не соответствует набору"
        );
        let stride = match (ch, row["format"].as_str()) {
            (None, Some("R8Unorm")) => 1,
            (None | Some(1 | 2 | 4 | 7), Some("Rg8Unorm")) => 2,
            (Some(3), Some("Rg16Float")) | (Some(0 | 5 | 6), Some("Rgba8Unorm")) => 4,
            _ => anyhow::bail!("Неизвестный формат канала MPP"),
        };
        budget.plane(size)?;
        let length = size as usize * size as usize * stride;
        let raw = self.read(&row["blob"], length)?;
        ensure!(raw.len() == length, "Неполная карта MPP");
        let rgba = match ch {
            None => raw
                .chunks_exact(stride)
                .flat_map(|p| [p[0], p.get(1).copied().unwrap_or(0), 0, 255])
                .collect(),
            Some(3) => raw
                .chunks_exact(4)
                .flat_map(|p| {
                    let value = |i: usize| half::f16::from_le_bytes([p[i], p[i + 1]]).to_f32();
                    let a = byte(value(0) * 0.5 + 0.5);
                    [a, a, a, byte(value(2))]
                })
                .collect(),
            Some(_) if stride == 2 => raw
                .chunks_exact(2)
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            _ => raw,
        };
        Ok(Plane::Bitmap(rgba))
    }

    fn fill(
        &mut self,
        row: &Value,
        layer: &mut Layer,
        size: u32,
        budget: &mut Budget,
        notes: &mut Vec<String>,
    ) -> Result<()> {
        let fill = &row["content"]["fill"];
        let number =
            |key: &str, default: f32| fill[key].as_f64().map(|n| n as f32).unwrap_or(default);
        let rgb = |key: &str, default: f32| {
            serde_json::from_value::<[f32; 3]>(fill[key].clone()).unwrap_or([default; 3])
        };
        let channels = [
            rgb("color", 0.8),
            [number("roughness", 0.5); 3],
            [number("metallic", 0.); 3],
            [0.5 + 0.5 * number("height", 0.); 3],
            [number("opacity", 1.); 3],
            rgb("emission", 0.),
            [0.5, 0.5, 1.],
            [number("specular", 0.5); 3],
        ];
        if !fill["graph"].is_null()
            || fill["projection"]
                .as_str()
                .is_some_and(|p| !p.eq_ignore_ascii_case("uv"))
            || number("tiling", 1.) != 1.
            || number("rotation", 0.) != 0.
            || fill["offset"]
                .as_array()
                .is_some_and(|v| v.iter().any(|n| n.as_f64() != Some(0.)))
        {
            notes.push(format!(
                "«{}» · использованы цвет и плоские UV без графа и преобразований заливки",
                layer.name
            ));
        }
        for (i, channel) in channels.into_iter().enumerate() {
            let enabled = fill["enabled"]
                .as_array()
                .filter(|a| a.len() >= 4)
                .map_or(i < 3, |a| {
                    a.get(i).is_some_and(|v| v.as_bool().unwrap_or(true))
                });
            if !enabled {
                continue;
            }
            let image = &row["images"][i];
            let [r, g, b] = channel.map(byte);
            let plane = if image.is_null() {
                Plane::Flat([r, g, b, 255])
            } else {
                budget.plane(size)?;
                let encoded = self.read(&image["data"], 64 << 20)?;
                let image_data = super::super::decode_image(encoded)?
                    .resize_exact(size, size, image::imageops::FilterType::Triangle)
                    .to_rgba8();
                let mut pixels = image_data.into_raw();
                for p in pixels.chunks_exact_mut(4) {
                    if matches!(i, 1 | 2 | 3 | 4 | 7) {
                        let v = match image["source"].as_str() {
                            Some("Alpha") => p[3],
                            Some("Green") => p[1],
                            Some("Blue") => p[2],
                            Some("Brightness") => byte(
                                (p[0] as f32 * 0.2126
                                    + p[1] as f32 * 0.7152
                                    + p[2] as f32 * 0.0722)
                                    / 255.,
                            ),
                            _ => p[0],
                        };
                        p[..3].fill(v);
                    }
                    p[3] = 255;
                }
                Plane::Bitmap(pixels)
            };
            layer.channels[i] = Some(plane);
        }
        Ok(())
    }
    fn layers(
        &mut self,
        set: &Value,
        size: u32,
        budget: &mut Budget,
        notes: &mut Vec<String>,
    ) -> Result<Vec<Layer>> {
        let rows = set["layers_bottom_to_top"]
            .as_array()
            .context("Нет списка слоёв MPP")?;
        ensure!(rows.len() <= 256, "Более 256 слоёв в наборе MPP");
        let mut ids = BTreeSet::new();
        let mut parents = vec![];
        let mut layers = vec![];
        for row in rows.iter().rev() {
            let content = &row["content"];
            let id = row["id"].as_u64().context("Нет номера слоя MPP")?;
            ensure!(ids.insert(id), "Повторяется номер слоя MPP");
            let kind = match content["kind"].as_str() {
                Some("fill") => "Fill",
                Some("folder") => "Folder",
                Some("paint") => "Paint",
                _ => anyhow::bail!("Неизвестный тип слоя MPP"),
            };
            let mut layer = Layer::new(row["name"].as_str().unwrap_or("Слой"), kind);
            layer.graph_id = Some(id);
            layer.depth = if let Some(parent) = row["parent"].as_u64() {
                parents
                    .iter()
                    .position(|&p| p == parent)
                    .context("Повреждена иерархия слоёв MPP")?
                    + 1
            } else {
                0
            };
            ensure!(layer.depth <= 8, "Вложенность MPP больше восьми уровней");
            parents.truncate(layer.depth);
            layer.visible = row["visible"].as_bool().unwrap_or(true);
            layer.opacity = row["opacity"].as_f64().unwrap_or(1.).clamp(0., 1.) as f32;
            match kind {
                "Folder" => {
                    parents.push(id);
                    layer.collapsed = !content["open"].as_bool().unwrap_or(true);
                    if !content["graph"].is_null() {
                        notes.push(format!("«{}» · граф папки не перенесён", layer.name));
                    }
                }
                "Fill" => self.fill(row, &mut layer, size, budget, notes)?,
                _ => {
                    for (i, channel) in content["channels"]
                        .as_array()
                        .context("Нет каналов слоя MPP")?
                        .iter()
                        .enumerate()
                    {
                        if !channel.is_null() {
                            ensure!(i < 8, "Неизвестный канал слоя MPP");
                            layer.channels[i] =
                                Some(self.texture(channel, Some(i), size, budget)?);
                        }
                    }
                }
            }
            layer.blend = match row["blend"].as_str().unwrap_or("Normal") {
                "Normal" => "Normal",
                "Multiply" => "Multiply",
                "Screen" => "Screen",
                "Overlay" => "Overlay",
                "Linear Dodge (Add)" if layer.channels[3].is_some() => "AddHeight",
                "Linear Dodge (Add)" => "Add",
                "Subtract" => "Subtract",
                "Darken" => "Darken",
                "Lighten" => "Lighten",
                other => {
                    notes.push(format!(
                        "«{}» · смешивание {other} заменено обычным",
                        layer.name
                    ));
                    "Normal"
                }
            };
            let mask = &row["mask"];
            if !mask.is_null() {
                layer.mask = Some(if mask["paint"].is_null() {
                    Plane::Flat([255, 0, 0, 255])
                } else {
                    self.texture(&mask["paint"], None, size, budget)?
                });
                if !mask["graph"].is_null()
                    || !mask["generator"].is_null()
                    || ["filters", "layers"]
                        .iter()
                        .any(|&k| mask[k].as_array().is_some_and(|a| !a.is_empty()))
                {
                    notes.push(format!(
                        "«{}» · сохранена растровая маска без процедурных эффектов",
                        layer.name
                    ));
                }
            }
            layers.push(layer);
        }
        layers.reverse();
        if layers.is_empty() {
            layers.push(Layer::new("Слой", "Paint"));
        }
        Ok(layers)
    }
}

pub(in crate::files::model::import) fn mpp(path: &Path) -> Result<Model> {
    let (mut archive, doc) = Archive::open(path)?;
    let mesh = &doc["mesh"];
    let vertices = archive.read(&mesh["vertices"], 2_000_000 * 48)?;
    let indices = archive.read(&mesh["indices"], 2_000_000 * 4)?;
    ensure!(
        !vertices.is_empty()
            && vertices.len().is_multiple_of(48)
            && !indices.is_empty()
            && indices.len().is_multiple_of(12),
        "Некорректная сетка MPP"
    );
    let center =
        Vec3::from_array(serde_json::from_value(mesh["center"].clone()).unwrap_or([0.; 3]));
    let scale = mesh["scale"].as_f64().unwrap_or(1.) as f32;
    ensure!(
        scale.is_finite() && scale > 0. && center.is_finite(),
        "Некорректный масштаб MPP"
    );
    let sets = doc["texture_sets"]
        .as_array()
        .filter(|v| !v.is_empty())
        .map_or(std::slice::from_ref(&doc), |v| v.as_slice());
    ensure!(sets.len() <= 1024, "Слишком много материалов MPP");
    let mut model = Model::default();
    let mut budget = Budget::default();
    let mut prev = 0;
    for set in sets {
        let [start, end] = if std::ptr::eq(set, &doc) {
            [0, indices.len() / 12]
        } else {
            serde_json::from_value::<[usize; 2]>(set["tris"].clone())?
        };
        ensure!(
            start == prev && end > start && end <= indices.len() / 12,
            "Неверный диапазон граней MPP"
        );
        prev = end;
        let mut part = Part::new(set["name"].as_str().unwrap_or("Материал"));
        part.color = [0.8, 0.8, 0.8, 1.];
        part.rough = 0.5;
        let mut remap = HashMap::new();
        for tri in indices[start * 12..end * 12].chunks_exact(12) {
            let mut face = [0; 3];
            for (slot, index) in face.iter_mut().zip(tri.chunks_exact(4)) {
                let index = u32::from_le_bytes(index.try_into()?) as usize;
                let pos = index * 48;
                let v = vertices
                    .get(pos..pos + 48)
                    .context("Индекс вершины MPP вне сетки")?;
                *slot = *remap.entry(index).or_insert_with(|| {
                    let f = |i: usize| f32::from_le_bytes(v[4 * i..4 * i + 4].try_into().unwrap());
                    part.vertex(
                        Vec3::new(f(0), f(1), f(2)) / scale + center,
                        Vec3::new(f(3), f(4), f(5)),
                        Vec2::new(f(6), f(7)),
                    )
                });
            }
            part.face(face[0], face[1], face[2]);
        }
        let size = set["resolution"].as_u64().unwrap_or(2048);
        ensure!(
            (128..=4096).contains(&size) && size.is_power_of_two(),
            "Недопустимое разрешение MPP"
        );
        let size = size as u32;
        let tile = if set["udim"].is_null() {
            None
        } else {
            Some(
                set["udim"]
                    .as_u64()
                    .filter(|i| (1001..=2000).contains(i))
                    .context("Неверная плитка UDIM")? as u32,
            )
        };
        let mut base = BASE;
        base[0] = [204, 204, 204, 255];
        base[1] = [128, 128, 128, 255];
        let layers = archive.layers(set, size, &mut budget, &mut model.warnings)?;
        let selected = set["selected"].as_u64().unwrap_or(0) as usize;
        if ["map_fixes", "map_levels"]
            .iter()
            .any(|&k| !set[k].is_null())
        {
            model.warnings.push(format!(
                "{} · правки запечённых карт не перенесены",
                part.name
            ));
        }
        let stack = Stack {
            size,
            base,
            layers,
            selected,
            tile,
        };
        attach(&mut model, &mut part, &stack, &mut budget)?;
        model.parts.push(part);
    }
    ensure!(
        prev == indices.len() / 12,
        "Наборы MPP покрывают не все грани"
    );
    Ok(model)
}
