//! Shared egui setup (fonts) for the windowed and headless entry points.

use std::path::Path;
use std::sync::Arc;

use egui::FontFamily;

/// Upload every patch for a texture in order. Release retired textures after submission.
pub(crate) fn upload_textures(
    renderer: &mut egui_wgpu::Renderer,
    gpu: &astrae_render::Gpu,
    mut changes: egui::TexturesDelta,
) -> impl Iterator<Item = egui::TextureId> + use<> {
    for (id, patches) in changes.set.drain() {
        for patch in patches {
            renderer.update_texture(&gpu.device, &gpu.queue, id, &patch);
        }
    }
    std::mem::take(&mut changes.free).into_iter()
}

/// Decode an image from the asset root into an egui image, downscaling when
/// either side exceeds the GPU texture limit.
pub fn load_color_image(root: &Path, path: &str, max_side: u32) -> Option<egui::ColorImage> {
    let image = astrae_assets::images::load(&crate::asset_paths::file(root, path).ok()?).ok()?;
    let (width, height) = (image.width(), image.height());
    let rgba = if width.max(height) > max_side {
        let scale = max_side as f32 / width.max(height) as f32;
        let target = (
            ((width as f32 * scale).round() as u32).max(1),
            ((height as f32 * scale).round() as u32).max(1),
        );
        image
            .resize_exact(target.0, target.1, image::imageops::FilterType::Triangle)
            .to_rgba8()
    } else {
        image.to_rgba8()
    };
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

pub fn setup_fonts(context: &egui::Context, root: &Path) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(bytes) =
        crate::asset_paths::file(root, "dialogue/font/LiberationSans.ttf").and_then(std::fs::read)
    {
        fonts.font_data.insert(
            "LiberationSans".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "LiberationSans".to_owned());
    }
    for (family, path) in [
        (
            "LiberationSansBold",
            "dialogue/font/LiberationSans-Bold.ttf",
        ),
        ("Calculator", "stress/Calculator.ttf"),
    ] {
        if let Ok(bytes) = crate::asset_paths::file(root, path).and_then(std::fs::read) {
            fonts.font_data.insert(
                family.to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Name(family.into()))
                .or_default()
                .insert(0, family.to_owned());
        }
    }
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts
        .families
        .entry(FontFamily::Name("LiberationSansBold".into()))
        .or_default()
        .extend(fallback);
    context.set_fonts(fonts);
}
