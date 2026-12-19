//! Draw the patient form and its interaction regions in paper texture coordinates.

use std::path::Path;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use astrae_assets::model::{ModelMesh, ModelVertex};
use glam::{Vec3, Vec3Swizzles};

// Original 768 x 1086 form at twice the layout resolution.
pub const WIDTH: u32 = 1536;
pub const HEIGHT: u32 = 2172;

const MARGIN: f32 = 76.0;
const CHOICE_SIZE: f32 = 67.0;
const CHOICE_LINE: f32 = 76.0;
const ROW_PADDING: f32 = 76.0;
const ROW_GAP: f32 = 28.0;

const PAPER: [u8; 3] = [247, 246, 240];
const INK: [u8; 3] = [2, 3, 3];
const BORDER: [u8; 3] = [128, 156, 133];
const MUTED: [u8; 3] = [9, 14, 11];
const RULE: [u8; 3] = [107, 128, 110];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaperAction {
    Choose(usize),
    Close,
}

pub struct PaperRow {
    pub min: glam::Vec2,
    pub max: glam::Vec2,
    pub action: PaperAction,
    lines: Vec<String>,
}

impl PaperRow {
    fn draw(&self, fonts: &PaperFonts, pixels: &mut [u8], first_row: f32, hovered: bool) {
        let y = self.min.y - first_row;
        let size = self.max - self.min;
        let x = self.min.x;
        let fill = if hovered {
            [166, 209, 173]
        } else {
            [235, 241, 232]
        };
        fill_rect(pixels, x, y, size.x, size.y, BORDER);
        fill_rect(pixels, x + 2.0, y + 2.0, size.x - 4.0, size.y - 4.0, fill);
        let font = if self.action == PaperAction::Close {
            &fonts.regular
        } else {
            &fonts.bold
        };
        for (index, line) in self.lines.iter().enumerate() {
            draw_text(
                pixels,
                font,
                CHOICE_SIZE,
                INK,
                x + 30.0,
                y + 97.0 + index as f32 * CHOICE_LINE,
                line,
            );
        }
    }

    pub fn contains(&self, point: glam::Vec2) -> bool {
        point.cmpge(self.min).all() && point.cmplt(self.max).all()
    }
}

/// Repaint only the old and new response. Upload one range so a renderer
/// that skipped an intermediate revision can still recover the full image.
pub fn update_hover(
    assets: &mut astrae_assets::Assets,
    texture: astrae_assets::model::TextureId,
    fonts: &PaperFonts,
    rows: &[PaperRow],
    previous: Option<PaperAction>,
    hovered: Option<PaperAction>,
) {
    if previous == hovered {
        return;
    }
    let changed = || {
        rows.iter()
            .filter(|row| Some(row.action) == previous || Some(row.action) == hovered)
    };
    let Some(first) = changed().next() else {
        return;
    };
    let last = changed().next_back().unwrap_or(first);
    if let Some(pixels) = assets.edit_texture_rows(texture, first.min.y as u32..last.max.y as u32) {
        for row in changed() {
            row.draw(fonts, pixels, first.min.y, Some(row.action) == hovered);
        }
    }
}

pub struct PaperFonts {
    regular: FontArc,
    bold: FontArc,
}

impl PaperFonts {
    pub fn load(root: &Path) -> Option<Self> {
        let load = |path| {
            FontArc::try_from_vec(std::fs::read(crate::asset_paths::file(root, path).ok()?).ok()?)
                .ok()
        };
        Some(Self {
            regular: load("dialogue/font/LiberationSans.ttf")?,
            bold: load("dialogue/font/LiberationSans-Bold.ttf")?,
        })
    }
}

pub struct PaperContent<'a> {
    pub notes: &'a [String],
    pub diagnosis: Option<&'a str>,
    pub choices: Option<&'a [(usize, &'a str)]>,
    pub hovered: Option<PaperAction>,
}

pub fn render_paper(fonts: &PaperFonts, content: PaperContent<'_>) -> (Vec<u8>, Vec<PaperRow>) {
    let PaperContent {
        notes,
        diagnosis,
        choices,
        hovered,
    } = content;
    let regular = &fonts.regular;
    let bold = &fonts.bold;
    let margin = MARGIN;
    let body_size = 71.5;
    let width = WIDTH as f32 - margin * 2.0;
    let mut buffer = [PAPER[0], PAPER[1], PAPER[2], 255].repeat((WIDTH * HEIGHT) as usize);
    draw_text(&mut buffer, bold, 103.0, INK, margin, 368.0, "Карта приёма");
    fill_rect(&mut buffer, margin, 416.0, width, 2.0, RULE);
    draw_text(
        &mut buffer,
        bold,
        49.0,
        MUTED,
        margin,
        486.0,
        "ЖАЛОБЫ · СО СЛОВ ПАЦИЕНТА",
    );

    let mut rows = Vec::new();
    let mut answers = Vec::new();
    if let Some(choices) = choices {
        for &(index, text) in choices {
            let text = format!("□  {}  {text}", index + 1);
            let lines = wrap_text(bold, CHOICE_SIZE, width - 60.0, &text);
            answers.push((PaperAction::Choose(index), lines));
        }
        answers.push((PaperAction::Close, vec!["К общему виду стола · Esc".into()]));
    }
    let answer_height: f32 = answers
        .iter()
        .map(|(_, lines)| lines.len() as f32 * CHOICE_LINE + ROW_PADDING + ROW_GAP)
        .sum();
    let notes_end = (1930.0 - answer_height).min(1500.0);
    let mut y = 580.0;
    if notes.is_empty() {
        draw_text(
            &mut buffer,
            regular,
            body_size,
            MUTED,
            margin,
            y,
            "Заполняется после беседы.",
        );
        y += 77.0;
    } else {
        'notes: for note in notes {
            for line in wrap_text(regular, body_size, width, note) {
                if y > notes_end {
                    draw_text(&mut buffer, regular, body_size, MUTED, margin, y, "…");
                    y += 60.0;
                    break 'notes;
                }
                draw_text(&mut buffer, regular, body_size, INK, margin, y, &line);
                y += 77.0;
            }
            y += 26.0;
        }
    }
    fill_rect(&mut buffer, margin, y - 46.0, width, 2.0, RULE);
    y -= 14.0;
    if choices.is_none() {
        draw_text(&mut buffer, bold, 49.0, MUTED, margin, y + 40.0, "ДИАГНОЗ");
        for (index, line) in wrap_text(regular, body_size, width, diagnosis.unwrap_or("Не выбран"))
            .iter()
            .enumerate()
        {
            draw_text(
                &mut buffer,
                regular,
                body_size,
                INK,
                margin,
                y + 130.0 + index as f32 * 77.0,
                line,
            );
        }
    }
    for (action, lines) in answers {
        let height = lines.len() as f32 * CHOICE_LINE + ROW_PADDING;
        let row = PaperRow {
            min: glam::Vec2::new(margin, y),
            max: glam::Vec2::new(margin + width, y + height),
            action,
            lines,
        };
        row.draw(fonts, &mut buffer, 0.0, hovered == Some(action));
        rows.push(row);
        y += height + ROW_GAP;
    }
    (buffer, rows)
}

/// Use only the six planar faces while the sheet rests on the board.
pub(crate) fn settled_mesh(source: &ModelMesh, printed: bool) -> Option<ModelMesh> {
    let points = source.vertices.iter().map(|v| Vec3::from_array(v.position));
    let first = Vec3::from_array(source.vertices.first()?.position);
    let (min, max) = points.fold((first, first), |(min, max), p| (min.min(p), max.max(p)));
    let top = [
        [min.x, max.y, min.z],
        [max.x, max.y, min.z],
        [max.x, max.y, max.z],
        [min.x, max.y, max.z],
    ];
    let bottom = top.map(|[x, _, z]| [x, min.y, z]);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut face = |corners: [[f32; 3]; 4], normal: Vec3| {
        let start = vertices.len() as u32;
        vertices.extend(corners.map(|position| ModelVertex {
            position,
            normal: normal.to_array(),
            uv: [
                (position[0] - min.x) / (max.x - min.x),
                (position[2] - min.z) / (max.z - min.z),
            ],
            color: [1.0; 4],
            ..Default::default()
        }));
        indices.extend([0, 2, 1, 0, 3, 2].map(|index| start + index));
    };
    if max.x <= min.x || max.z <= min.z || (!printed && max.y <= min.y) {
        return None;
    }
    if printed {
        face(top, Vec3::Y);
    } else {
        face([bottom[3], bottom[2], bottom[1], bottom[0]], Vec3::NEG_Y);
        for (i, normal) in [Vec3::NEG_Z, Vec3::X, Vec3::Z, Vec3::NEG_X]
            .into_iter()
            .enumerate()
        {
            let next = (i + 1) % 4;
            face([bottom[i], bottom[next], top[next], top[i]], normal);
        }
    }
    Some(ModelMesh {
        vertices,
        indices,
        radius: source.radius,
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    })
}

/// Intersect the authored writable surface in the mesh's local space.
pub fn paper_point(
    origin: glam::Vec3,
    direction: glam::Vec3,
    world_from_paper: glam::Mat4,
    min: glam::Vec3,
    max: glam::Vec3,
) -> Option<glam::Vec2> {
    let paper_from_world = world_from_paper.inverse();
    let origin = paper_from_world.transform_point3(origin);
    let direction = paper_from_world.transform_vector3(direction);
    let size = (max - min).xz();
    if size.min_element() <= 0.0 || direction.y >= -1e-7 {
        return None;
    }
    let distance = (max.y - origin.y) / direction.y;
    if distance < 0.0 {
        return None;
    }
    let uv = ((origin + direction * distance) - min).xz() / size;
    (uv.is_finite() && uv.cmpge(glam::Vec2::ZERO).all() && uv.cmple(glam::Vec2::ONE).all())
        .then_some(uv * glam::Vec2::new(WIDTH as f32, HEIGHT as f32))
}

fn fill_rect(buffer: &mut [u8], x: f32, y: f32, width: f32, height: f32, color: [u8; 3]) {
    let x0 = x.max(0.0) as u32;
    let y0 = y.max(0.0) as u32;
    let x1 = ((x + width).min(WIDTH as f32)) as u32;
    let y1 = ((y + height).min((buffer.len() / (WIDTH as usize * 4)) as f32)) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            let index = ((py * WIDTH + px) * 4) as usize;
            buffer[index] = color[0];
            buffer[index + 1] = color[1];
            buffer[index + 2] = color[2];
            buffer[index + 3] = 255;
        }
    }
}

fn draw_text(
    buffer: &mut [u8],
    font: &FontArc,
    size: f32,
    color: [u8; 3],
    x: f32,
    baseline: f32,
    text: &str,
) -> f32 {
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    let mut cursor = x;
    for ch in text.chars() {
        let glyph_id = font.glyph_id(ch);
        let glyph = glyph_id.with_scale_and_position(scale, point(cursor, baseline));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px >= 0
                    && py >= 0
                    && (px as u32) < WIDTH
                    && (py as usize) < buffer.len() / (WIDTH as usize * 4)
                {
                    blend(buffer, px as u32, py as u32, color, coverage);
                }
            });
        }
        cursor += scaled.h_advance(glyph_id);
    }
    cursor
}

fn blend(buffer: &mut [u8], x: u32, y: u32, color: [u8; 3], coverage: f32) {
    let index = ((y * WIDTH + x) * 4) as usize;
    let alpha = coverage.clamp(0.0, 1.0);
    for channel in 0..3 {
        let destination = buffer[index + channel] as f32;
        buffer[index + channel] =
            (destination * (1.0 - alpha) + color[channel] as f32 * alpha) as u8;
    }
    buffer[index + 3] = 255;
}

fn text_width(font: &FontArc, size: f32, text: &str) -> f32 {
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    text.chars()
        .map(|ch| scaled.h_advance(font.glyph_id(ch)))
        .sum()
}

fn wrap_text(font: &FontArc, size: f32, max_width: f32, text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if current.is_empty() || text_width(font, size, &candidate) <= max_width {
            current = candidate;
        } else {
            lines.push(std::mem::take(&mut current));
            current = word.to_owned();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_tracks_the_paper_through_rotation_and_non_uniform_scale() {
        use glam::{Mat4, Quat, Vec2, Vec3};

        let pose = Mat4::from_scale_rotation_translation(
            Vec3::new(1.4, 0.6, 2.0),
            Quat::from_rotation_x(0.55) * Quat::from_rotation_y(-0.3),
            Vec3::new(3.0, 1.0, -4.0),
        );
        let min = Vec3::new(-0.105, 0.0, -0.1485);
        let max = Vec3::new(0.105, 0.001, 0.1485);
        let local = Vec3::new(0.0525, max.y, -0.07425);
        let origin = pose.transform_point3(local + Vec3::Y);
        let direction = pose.transform_vector3(Vec3::NEG_Y).normalize();
        let point = paper_point(origin, direction, pose, min, max).unwrap();
        assert!(point.distance(Vec2::new(0.75 * WIDTH as f32, 0.25 * HEIGHT as f32)) < 0.01);
        assert!(paper_point(origin, -direction, pose, min, max).is_none());
        assert!(
            paper_point(
                origin + pose.transform_vector3(Vec3::X),
                direction,
                pose,
                min,
                max
            )
            .is_none()
        );
    }

    #[test]
    fn incremental_row_highlights_match_a_full_reprint() {
        let mut assets = astrae_assets::Assets::default();
        let fonts = PaperFonts::load(&crate::test_assets_root()).unwrap();
        let choices = [
            (0, "Синдром гиперчувствительной кожи"),
            (1, "Синдром переполнения"),
            (2, "Синдром врача-зависимости"),
            (3, "Вернуться к справочнику"),
        ];
        let notes = ["От лёгкого касания меня бросает в жар.".to_owned()];
        let render = |hovered| {
            render_paper(
                &fonts,
                PaperContent {
                    notes: &notes,
                    diagnosis: None,
                    choices: Some(&choices),
                    hovered,
                },
            )
        };
        let (rgba, rows) = render(None);
        let id = assets.add_texture(astrae_assets::model::Texture {
            label: "form".into(),
            width: WIDTH,
            height: HEIGHT,
            srgb: true,
            rgba,
        });
        assert_eq!(rows.len(), 5);
        assert!(rows.last().unwrap().max.y < HEIGHT as f32);
        let mut current = None;
        for next in [
            Some(PaperAction::Choose(0)),
            Some(PaperAction::Choose(1)),
            Some(PaperAction::Close),
            None,
        ] {
            let before = assets.texture_version(id);
            update_hover(&mut assets, id, &fonts, &rows, current, next);
            let changed = assets.texture_changed_rows(id, before);
            assert!(!changed.is_empty() && changed.len() < HEIGHT as usize / 2);
            assert!(assets.texture(id).rgba == render(next).0);
            current = next;
        }
        let version = assets.texture_version(id);
        update_hover(&mut assets, id, &fonts, &rows, current, current);
        assert_eq!(assets.texture_version(id), version);
    }

    #[test]
    fn paper_texture_contains_ink_and_wraps_notes() {
        let root = crate::test_assets_root();
        let notes = vec![
            "Даже лёгкое касание вызывает жар и дрожь, которые не проходят несколько минут."
                .to_owned(),
            "Симптомы усиливаются в тесных помещениях.".to_owned(),
        ];
        let fonts = PaperFonts::load(&root).expect("fonts load");
        let (rgba, _) = render_paper(
            &fonts,
            PaperContent {
                notes: &notes,
                diagnosis: None,
                choices: None,
                hovered: None,
            },
        );
        assert_eq!(rgba.len(), (WIDTH * HEIGHT * 4) as usize);
        let dark = rgba
            .chunks_exact(4)
            .filter(|pixel| pixel[0] < 120 && pixel[1] < 120)
            .count();
        let paper = rgba
            .chunks_exact(4)
            .filter(|pixel| pixel[0] > 220 && pixel[1] > 220)
            .count();
        assert!(dark > 2_000, "rendered text pixels: {dark}");
        assert!(paper > 500_000, "paper background pixels: {paper}");
        assert_eq!(rgba[0], PAPER[0]);
        assert_eq!(rgba[3], 255);
    }
}
