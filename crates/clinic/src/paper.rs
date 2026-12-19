//! Draw the patient form and its interaction regions in paper texture coordinates.

use std::path::Path;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use astrae_assets::model::{ModelMesh, ModelVertex};
use glam::{Vec3, Vec3Swizzles};

pub const WIDTH: u32 = 1024;
pub const HEIGHT: u32 = 1448;

const PAPER: [u8; 3] = [242, 237, 223];
const INK: [u8; 3] = [43, 43, 38];
const ACCENT: [u8; 3] = [140, 58, 47];
const MUTED: [u8; 3] = [126, 124, 113];
const RULE: [u8; 3] = [190, 183, 164];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaperAction {
    Choose(usize),
    Close,
}

pub struct PaperRow {
    pub min: glam::Vec2,
    pub max: glam::Vec2,
    pub action: PaperAction,
}

impl PaperRow {
    pub fn contains(&self, point: glam::Vec2) -> bool {
        point.cmpge(self.min).all() && point.cmplt(self.max).all()
    }
}

pub struct PaperFonts {
    regular: FontArc,
    bold: FontArc,
}

impl PaperFonts {
    pub fn load(root: &Path) -> Option<Self> {
        let load = |path| FontArc::try_from_vec(std::fs::read(root.join(path)).ok()?).ok();
        Some(Self {
            regular: load("dialogue/font/LiberationSans.ttf")?,
            bold: load("dialogue/font/LiberationSans-Bold.ttf")?,
        })
    }
}

pub struct PaperContent<'a> {
    pub name: &'a str,
    pub age: u16,
    pub notes: &'a [String],
    pub diagnosis: Option<&'a str>,
    pub choices: Option<&'a [(usize, &'a str)]>,
    pub hovered: Option<PaperAction>,
}

pub fn render_paper(fonts: &PaperFonts, content: PaperContent<'_>) -> (Vec<u8>, Vec<PaperRow>) {
    let PaperContent {
        name,
        age,
        notes,
        diagnosis,
        choices,
        hovered,
    } = content;
    let regular = &fonts.regular;
    let bold = &fonts.bold;
    let margin = 72.0;
    let body_size = 40.0;
    let choice_size = 46.0;
    let choice_line = 57.0;
    let width = WIDTH as f32 - margin * 2.0;
    let mut buffer = [PAPER[0], PAPER[1], PAPER[2], 255].repeat((WIDTH * HEIGHT) as usize);
    let age_label = match age {
        11..=14 => "лет",
        _ if age % 10 == 1 && age % 100 != 11 => "год",
        _ if (2..=4).contains(&(age % 10)) && !(12..=14).contains(&(age % 100)) => "года",
        _ => "лет",
    };
    draw_text(&mut buffer, bold, 54.0, INK, margin, 186.0, "Карта приёма");
    draw_text(
        &mut buffer,
        regular,
        37.0,
        INK,
        margin,
        231.0,
        &format!("{name}, {age} {age_label}"),
    );
    fill_rect(&mut buffer, margin, 257.0, width, 2.0, RULE);
    draw_text(
        &mut buffer,
        bold,
        29.0,
        MUTED,
        margin,
        310.0,
        "ЖАЛОБЫ · СО СЛОВ ПАЦИЕНТА",
    );

    let mut rows = Vec::new();
    let mut answers = Vec::new();
    if let Some(choices) = choices {
        for &(index, text) in choices {
            let text = format!("□  {}  {text}", index + 1);
            let lines = wrap_text(bold, choice_size, width - 42.0, &text);
            answers.push((PaperAction::Choose(index), lines));
        }
        answers.push((PaperAction::Close, vec!["К общему виду стола · Esc".into()]));
    }
    let answer_height: f32 = answers
        .iter()
        .map(|(_, lines)| lines.len() as f32 * choice_line + 17.0)
        .sum();
    let notes_end = (1290.0 - answer_height).min(1000.0);
    let mut y = 372.0;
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
        y += 50.0;
    } else {
        'notes: for note in notes {
            for line in wrap_text(regular, body_size, width, note) {
                if y > notes_end {
                    draw_text(&mut buffer, regular, body_size, MUTED, margin, y, "…");
                    y += 40.0;
                    break 'notes;
                }
                draw_text(&mut buffer, regular, body_size, INK, margin, y, &line);
                y += 50.0;
            }
            y += 12.0;
        }
    }
    fill_rect(&mut buffer, margin, y + 4.0, width, 2.0, RULE);
    y += 64.0;
    if choices.is_none() {
        draw_text(&mut buffer, bold, 23.0, MUTED, margin, y, "ДИАГНОЗ");
        for (index, line) in wrap_text(regular, 36.0, width, diagnosis.unwrap_or("Не выбран"))
            .iter()
            .enumerate()
        {
            draw_text(
                &mut buffer,
                regular,
                36.0,
                INK,
                margin,
                y + 55.0 + index as f32 * 46.0,
                line,
            );
        }
    }
    for (action, lines) in answers {
        let height = lines.len() as f32 * choice_line + 13.0;
        if hovered == Some(action) {
            fill_rect(&mut buffer, margin, y, width, height, [227, 214, 190]);
            fill_rect(&mut buffer, margin, y, 5.0, height, ACCENT);
        }
        for (index, line) in lines.iter().enumerate() {
            draw_text(
                &mut buffer,
                bold,
                choice_size,
                INK,
                margin + 20.0,
                y + 51.0 + index as f32 * choice_line,
                line,
            );
        }
        rows.push(PaperRow {
            min: glam::Vec2::new(margin, y),
            max: glam::Vec2::new(margin + width, y + height),
            action,
        });
        y += height + 4.0;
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
    let y1 = ((y + height).min(HEIGHT as f32)) as u32;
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
                if px >= 0 && py >= 0 && (px as u32) < WIDTH && (py as u32) < HEIGHT {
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
                name: "Пациентка",
                age: 19,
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
