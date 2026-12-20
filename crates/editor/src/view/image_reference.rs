//! Freeze an image dropped onto a scene as a portable, editor-only GLB.
//! The source can be moved or removed without breaking the reference.
use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use astrae_assets::{authoring::resolve_asset, files::IMAGE_REFERENCES};
use image::ImageEncoder;
use serde_json::json;

use crate::editor::images::{Decoded, decode_rgba};

pub(super) fn prepare(root: &Path, source: &Path) -> Result<(PathBuf, String)> {
    let image = decode_rgba(&resolve_asset(root, source)?, [2048, 2048])?;
    let bytes = plane(image)?;
    let path = Path::new(IMAGE_REFERENCES).join(format!("{}.glb", blake3::hash(&bytes).to_hex()));
    let folder = root.join(IMAGE_REFERENCES);
    match fs::create_dir(&folder) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    ensure!(
        fs::symlink_metadata(&folder)?.is_dir(),
        "Некорректная папка референсов"
    );
    let dest = astrae_assets::files::destination(root, &path)?;
    if let Err(error) = bevy_scene_format::atomic_create(&dest, &bytes) {
        let matches = error.kind() == std::io::ErrorKind::AlreadyExists
            && fs::symlink_metadata(&dest)
                .is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
            && fs::read(&dest).is_ok_and(|data| data == bytes);
        if !matches {
            return Err(error.into());
        }
    }
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let name = format!("Референс · {stem}")
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    Ok((path, name))
}

fn plane(
    Decoded {
        pixels,
        source_size,
    }: Decoded,
) -> Result<Vec<u8>> {
    ensure!(
        source_size.is_finite() && source_size.min_elem() > 0.,
        "Изображение пустое"
    );
    let size = source_size * (2. / source_size.max_elem());
    let x = size.x * 0.5;
    let y = size.y;
    let alpha = if pixels.pixels.chunks_exact(4).any(|rgba| rgba[3] < 255) {
        "BLEND"
    } else {
        "OPAQUE"
    };
    // Tightly packed little-endian positions, UVs and indices, followed by PNG.
    let mut data = Vec::new();
    for value in [
        -x, 0., 0., x, 0., 0., x, y, 0., -x, y, 0., 0., 1., 1., 1., 1., 0., 0., 0.,
    ] {
        data.extend(value.to_le_bytes());
    }
    for index in [0u16, 1, 2, 0, 2, 3] {
        data.extend(index.to_le_bytes());
    }
    let start = data.len();
    image::codecs::png::PngEncoder::new(&mut data).write_image(
        &pixels.pixels,
        pixels.width,
        pixels.height,
        image::ExtendedColorType::Rgba8,
    )?;
    let mut descriptor = serde_json::to_vec(&json!({
        "asset":{"version":"2.0","generator":"Astrae Editor"},
        "extensionsUsed":["KHR_materials_unlit"],
        "scene":0, "scenes":[{"nodes":[0]}], "nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"indices":2,"material":0}]}],
        "materials":[{"name":"Изображение","doubleSided":true,"alphaMode":alpha,
            "pbrMetallicRoughness":{"baseColorTexture":{"index":0}},
            "extensions":{"KHR_materials_unlit":{}}}],
        "textures":[{"source":0}], "images":[{"bufferView":3,"mimeType":"image/png"}],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[-x,0,0],"max":[x,y,0]},
            {"bufferView":1,"componentType":5126,"count":4,"type":"VEC2"},
            {"bufferView":2,"componentType":5123,"count":6,"type":"SCALAR"}],
        "bufferViews":[
            {"buffer":0,"byteOffset":0,"byteLength":48,"target":34962},
            {"buffer":0,"byteOffset":48,"byteLength":32,"target":34962},
            {"buffer":0,"byteOffset":80,"byteLength":12,"target":34963},
            {"buffer":0,"byteOffset":start,"byteLength":data.len()-start}],
        "buffers":[{"byteLength":data.len()}]
    }))?;
    descriptor.resize(descriptor.len().next_multiple_of(4), b' ');
    data.resize(data.len().next_multiple_of(4), 0);
    let len = 28 + descriptor.len() + data.len();
    let mut glb = Vec::with_capacity(len);
    glb.extend(b"glTF");
    glb.extend(2u32.to_le_bytes());
    glb.extend((len as u32).to_le_bytes());
    for (kind, payload) in [(b"JSON", descriptor), (b"BIN\0", data)] {
        glb.extend((payload.len() as u32).to_le_bytes());
        glb.extend(kind);
        glb.extend(payload);
    }
    Ok(glb)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../ai-tests/editor/checks/image_reference.rs"
    ));
}
