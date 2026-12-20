//! Bounded image decoding shared by the browser, image tabs and references.
use anyhow::{Context, Result, ensure};
use egui::{Color32, ColorImage, Rect, Vec2, pos2, vec2};
use image::DynamicImage;
use std::path::Path;

pub fn decode(path: &Path, max: [u32; 2]) -> Result<ColorImage> {
    if astrae_assets::images::is_document(path) {
        return crate::editor::images::decode(path, max);
    }
    let meta = path.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 256 << 20,
        "Изображение превышает 256 МБ"
    );
    let is_svg = path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("svg"));
    let (size, mut pixels) = if is_svg {
        use resvg::{tiny_skia as skia, usvg};
        let bytes = bevy_scene_format::read_limited(path, 12 << 20)?;
        let mut opt = usvg::Options::default();
        opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = usvg::Tree::from_data(&bytes, &opt).context("Не удалось прочитать SVG")?;
        let size = vec2(tree.size().width(), tree.size().height());
        ensure!(
            size.is_finite() && size.x > 0. && size.y > 0.,
            "Неверный размер SVG"
        );
        let scale = (max[0] as f32 / size.x)
            .min(max[1] as f32 / size.y)
            .min(if max[0] > 512 { 4. } else { 1. });
        let dims = (size * scale).ceil().max(Vec2::splat(1.));
        let mut map =
            skia::Pixmap::new(dims.x as u32, dims.y as u32).context("Слишком большой SVG")?;
        resvg::render(
            &tree,
            skia::Transform::from_scale(scale, scale),
            &mut map.as_mut(),
        );
        (
            size,
            ColorImage::from_rgba_premultiplied(
                [map.width() as usize, map.height() as usize],
                map.data(),
            ),
        )
    } else {
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(256 << 20);
        reader.limits(limits);
        let image = reader
            .decode()
            .context("Не удалось декодировать изображение")?;
        let size = vec2(image.width() as f32, image.height() as f32);
        let rgba = if image.width() > max[0] || image.height() > max[1] {
            DynamicImage::thumbnail(&image, max[0], max[1]).into_rgba8()
        } else {
            image.into_rgba8()
        };
        (
            size,
            ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            ),
        )
    };
    pixels = pixels.with_source_size(size);
    Ok(pixels)
}

/// One batched mesh, clipped to the visible portion even at maximum zoom.
pub fn checker(ui: &egui::Ui, area: Rect, cell: f32) {
    let bounds = area.intersect(ui.clip_rect());
    if !bounds.is_positive() {
        return;
    }
    let painter = ui.painter_at(bounds);
    painter.rect_filled(bounds, 0., Color32::from_rgb(48, 48, 57));
    let mut mesh = egui::Mesh::default();
    let a = ((bounds.min - area.min) / cell).floor();
    let b = ((bounds.max - area.min) / cell).ceil();
    for row in a.y as i32..b.y as i32 {
        for col in a.x as i32..b.x as i32 {
            if (col + row) % 2 == 0 {
                let origin = pos2(
                    area.min.x + col as f32 * cell,
                    area.min.y + row as f32 * cell,
                );
                mesh.add_colored_rect(
                    Rect::from_min_size(origin, Vec2::splat(cell)),
                    Color32::from_rgb(70, 69, 80),
                );
            }
        }
    }
    painter.add(mesh);
}
