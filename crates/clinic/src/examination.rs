//! Examination modes of the consultation: the right-hand sidebar with the
//! three mode icons, hotkeys, complaint repetition and stethoscope breathing.

use std::path::Path;

use anyhow::Result;
use astrae_assets::Assets;
use astrae_audio::{Audio, AudioHandle};
use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Vec2};
use glam::{Mat3, Mat4, Quat, Vec3};

use crate::office::PatientContact;
use crate::prop::ModelProp;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExamMode {
    #[default]
    Dialogue,
    Palpation,
    Stethoscope,
}

const ICONS: [&str; 3] = [
    "ui/examination/dialogue.png",
    "ui/examination/palpation.png",
    "ui/examination/stethoscope.png",
];
pub const BREATHING_NORMAL: &str = "audio/examination/breathing_normal.ogg";
pub const BREATHING_RAPID: &str = "audio/examination/breathing_rapid.ogg";

pub struct Examination {
    pub mode: ExamMode,
    textures: [Option<TextureHandle>; 3],
    breathing: Option<(String, AudioHandle)>,
    last_patient: Option<usize>,
    pointing: Option<ModelProp>,
    relaxed: Option<ModelProp>,
    stethoscope: Option<ModelProp>,
    patient_glow: f32,
    palpation_contact: Option<PatientContact>,
    palpation_pressure: f32,
    reaction_pressing: bool,
}

impl Default for Examination {
    fn default() -> Self {
        Self::new()
    }
}

impl Examination {
    pub fn new() -> Self {
        Self {
            mode: ExamMode::Dialogue,
            textures: [None, None, None],
            breathing: None,
            last_patient: None,
            pointing: None,
            relaxed: None,
            stethoscope: None,
            patient_glow: 0.0,
            palpation_contact: None,
            palpation_pressure: 0.0,
            reaction_pressing: false,
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context, root: &Path) {
        for (index, path) in ICONS.iter().enumerate() {
            if self.textures[index].is_some() {
                continue;
            }
            if let Some(image) = crate::ui::load_color_image(root, path, 512) {
                self.textures[index] =
                    Some(ctx.load_texture(format!("exam/{path}"), image, TextureOptions::LINEAR));
            }
        }
    }

    /// Remember which patient is in consultation so the mode resets to
    /// "Разговор" for every new visit.
    pub fn sync_patient(&mut self, patient: Option<usize>) {
        if self.last_patient != patient {
            self.last_patient = patient;
            self.mode = ExamMode::Dialogue;
        }
    }

    pub fn clear(&mut self) {
        self.breathing = None;
        self.last_patient = None;
        self.mode = ExamMode::Dialogue;
        self.patient_glow = 0.0;
        self.palpation_contact = None;
        self.palpation_pressure = 0.0;
        self.reaction_pressing = false;
        self.hide_tools();
    }

    pub fn palpation_pressure(&self) -> f32 {
        self.palpation_pressure
    }

    pub fn reaction_pressing(&self) -> bool {
        self.reaction_pressing
    }

    pub fn set_reaction_pressing(&mut self, pressing: bool) {
        self.reaction_pressing = pressing;
    }

    /// Track finger pressure for the skin indentation effect.
    pub fn update_palpation(&mut self, contact: Option<PatientContact>, pressed: bool, dt: f32) {
        let target = if contact.is_some() && pressed {
            1.0
        } else {
            0.0
        };
        let step = dt / 0.08;
        self.palpation_pressure = (self.palpation_pressure
            + (target - self.palpation_pressure).clamp(-step, step))
        .clamp(0.0, 1.0);
        self.palpation_contact = contact;
    }

    /// Contact point, normal, radius and depth for the current press.
    pub fn palpation_indent(&self) -> Option<(Vec3, Vec3, f32, f32)> {
        let contact = self.palpation_contact?;
        if self.palpation_pressure <= 0.001 {
            return None;
        }
        Some((
            contact.point,
            contact.normal,
            0.045,
            0.0045 * self.palpation_pressure,
        ))
    }

    /// Ease the mint patient highlight towards `hovered`.
    pub fn update_patient_glow(&mut self, hovered: bool, dt: f32) {
        let target = if hovered { 1.0 } else { 0.0 };
        let duration = if target > self.patient_glow {
            0.14
        } else {
            0.18
        };
        let step = dt / duration;
        self.patient_glow =
            (self.patient_glow + (target - self.patient_glow).clamp(-step, step)).clamp(0.0, 1.0);
    }

    pub fn patient_glow(&self) -> f32 {
        self.patient_glow
    }

    pub fn load_tools(&mut self, assets: &mut Assets, root: &Path) -> Result<()> {
        self.pointing = Some(ModelProp::spawn(
            assets,
            &root.join("models/examination/hand.glb"),
            Mat4::IDENTITY,
            None,
        )?);
        self.relaxed = Some(ModelProp::spawn(
            assets,
            &root.join("models/examination/hover_hand.glb"),
            Mat4::IDENTITY,
            None,
        )?);
        self.stethoscope = Some(ModelProp::spawn(
            assets,
            &root.join("models/stethoscope/stethoscope.glb"),
            Mat4::IDENTITY,
            None,
        )?);
        self.hide_tools();
        Ok(())
    }

    pub fn hide_tools(&mut self) {
        for tool in [&mut self.pointing, &mut self.relaxed, &mut self.stethoscope] {
            if let Some(tool) = tool {
                tool.visible = false;
            }
        }
    }

    pub fn show_palpation(&mut self, contact: &PatientContact, camera: Quat, pressed: bool) {
        self.stethoscope_hide();
        if pressed {
            self.relaxed_hide();
            if let Some(rotation) = hand_rotation(contact.normal, camera)
                && let Some(hand) = &mut self.pointing
            {
                hand.visible = true;
                hand.transform = Mat4::from_rotation_translation(
                    rotation,
                    contact.point + contact.normal * 0.001,
                );
            }
        } else {
            self.pointing_hide();
            if let Some(hand) = &mut self.relaxed {
                hand.visible = true;
                hand.transform = Mat4::from_rotation_translation(
                    hover_rotation(camera),
                    contact.point + contact.normal * 0.001 + camera * Vec3::Z * 0.10,
                );
            }
        }
    }

    pub fn show_stethoscope(&mut self, contact: &PatientContact, camera: Quat, pressed: bool) {
        self.pointing_hide();
        self.relaxed_hide();
        if let Some(rotation) = surface_rotation(contact.normal, camera)
            && let Some(tool) = &mut self.stethoscope
        {
            let clearance = if pressed { 0.001 } else { 0.018 };
            tool.visible = true;
            tool.transform = Mat4::from_rotation_translation(
                rotation,
                contact.point + contact.normal * clearance,
            );
        }
    }

    fn pointing_hide(&mut self) {
        if let Some(tool) = &mut self.pointing {
            tool.visible = false;
        }
    }

    fn relaxed_hide(&mut self) {
        if let Some(tool) = &mut self.relaxed {
            tool.visible = false;
        }
    }

    fn stethoscope_hide(&mut self) {
        if let Some(tool) = &mut self.stethoscope {
            tool.visible = false;
        }
    }

    pub fn tools_visible(&self) -> (bool, bool, bool) {
        (
            self.pointing.as_ref().is_some_and(|tool| tool.visible),
            self.relaxed.as_ref().is_some_and(|tool| tool.visible),
            self.stethoscope.as_ref().is_some_and(|tool| tool.visible),
        )
    }

    pub fn append_tools<'a>(&'a self, out: &mut Vec<astrae_render::PbrObject<'a>>) {
        for tool in [&self.pointing, &self.relaxed, &self.stethoscope] {
            if let Some(tool) = tool {
                tool.append_objects(out);
            }
        }
    }

    /// Start the normal/rapid breathing loop when the stethoscope is pressed
    /// against the patient; stop it as soon as contact is lost.
    pub fn set_breathing(&mut self, audio: &Audio, wanted: Option<&str>) {
        let current = self.breathing.as_ref().map(|(path, _)| path.as_str());
        if current == wanted {
            return;
        }
        self.breathing = None;
        if let Some(path) = wanted
            && let Some(handle) = audio.looped(path, 0.65)
        {
            self.breathing = Some((path.to_owned(), handle));
        }
    }

    /// Draw the sidebar and return the mode selected by a click.
    pub fn show(&mut self, ctx: &egui::Context, root: &Path, enabled: bool) -> Option<ExamMode> {
        if !enabled {
            return None;
        }
        self.ensure_textures(ctx, root);
        let screen = ctx.content_rect();
        let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
        if scale <= 0.0 {
            return None;
        }
        let button = 80.0 * scale;
        let gap = 7.0 * scale;
        let padding = 8.0 * scale;
        let radius = 13.0 * scale;
        let panel_size = Vec2::new(
            button + padding * 2.0,
            button * 3.0 + gap * 2.0 + padding * 2.0,
        );
        let panel = Rect::from_min_size(
            Pos2::new(
                screen.max.x - 20.0 * scale - panel_size.x,
                screen.center().y - panel_size.y * 0.5,
            ),
            panel_size,
        );
        let mut selected = None;
        egui::Area::new(egui::Id::new("examination_sidebar"))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .movable(false)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_clip_rect(screen);
                let painter = ui.painter().clone();
                painter.rect_filled(
                    panel,
                    20.0 * scale,
                    Color32::from_rgba_unmultiplied(9, 17, 15, 237),
                );
                painter.rect_stroke(
                    panel,
                    20.0 * scale,
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(179, 209, 189, 89)),
                    egui::StrokeKind::Inside,
                );
                let modes = [
                    ExamMode::Dialogue,
                    ExamMode::Palpation,
                    ExamMode::Stethoscope,
                ];
                let captions = ["Разговор", "Пальпация", "Стетоскоп"];
                for (index, mode) in modes.into_iter().enumerate() {
                    let rect = Rect::from_min_size(
                        Pos2::new(
                            panel.min.x + padding,
                            panel.min.y + padding + index as f32 * (button + gap),
                        ),
                        Vec2::splat(button),
                    );
                    let response = ui
                        .interact(
                            rect,
                            ui.id().with(("exam_mode", index)),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let active = self.mode == mode;
                    let fill = if active {
                        Color32::from_rgba_unmultiplied(61, 110, 87, 242)
                    } else if response.hovered() {
                        Color32::from_rgba_unmultiplied(43, 64, 54, 217)
                    } else {
                        Color32::TRANSPARENT
                    };
                    if fill != Color32::TRANSPARENT {
                        painter.rect_filled(rect, radius, fill);
                    }
                    if active {
                        painter.rect_stroke(
                            rect,
                            radius,
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(153, 201, 166, 217)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let icon_size = 31.0 * scale;
                    if let Some(texture) = &self.textures[index] {
                        let image = Rect::from_center_size(
                            Pos2::new(rect.center().x, rect.center().y - 4.0 * scale),
                            Vec2::splat(icon_size),
                        );
                        painter.image(
                            texture.id(),
                            image,
                            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    painter.text(
                        Pos2::new(rect.center().x, rect.max.y - 11.0 * scale),
                        Align2::CENTER_CENTER,
                        format!("{} · {}", captions[index], index + 1),
                        FontId::proportional(9.0 * scale),
                        if active {
                            Color32::WHITE
                        } else {
                            Color32::from_rgba_unmultiplied(196, 214, 202, 190)
                        },
                    );
                    if response.clicked() {
                        selected = Some(mode);
                    }
                }
            });
        if let Some(mode) = selected {
            self.mode = mode;
        }
        selected
    }
}

fn hand_rotation(normal: Vec3, camera: Quat) -> Option<Quat> {
    let normal = normal.try_normalize()?;
    let down_right = camera * (Vec3::X - Vec3::Y).normalize();
    let tangent = (down_right - normal * down_right.dot(normal)).normalize_or_zero();
    let wrist = (normal + tangent).try_normalize()?;
    let toward_camera = camera * Vec3::Z;
    let mut dorsal = toward_camera - wrist * toward_camera.dot(wrist);
    if dorsal.length_squared() < 1e-6 {
        let camera_right = camera * Vec3::X;
        dorsal = camera_right - wrist * camera_right.dot(wrist);
    }
    let dorsal = dorsal.try_normalize()?;
    let side = wrist.cross(dorsal).try_normalize()?;
    Some(Quat::from_mat3(&Mat3::from_cols(side.cross(wrist), side, wrist)).normalize())
}

fn hover_rotation(camera: Quat) -> Quat {
    let dorsal = camera * Vec3::Z;
    let wrist = camera * (Vec3::X - Vec3::Y).normalize();
    let side = wrist.cross(dorsal);
    Quat::from_mat3(&Mat3::from_cols(dorsal, side, wrist)).normalize()
}

fn surface_rotation(normal: Vec3, camera: Quat) -> Option<Quat> {
    let normal = normal.try_normalize()?;
    let down = camera * Vec3::NEG_Y;
    let tail = (down - normal * down.dot(normal))
        .try_normalize()
        .or_else(|| {
            let right = camera * Vec3::X;
            (right - normal * right.dot(normal)).try_normalize()
        })?;
    let right = normal.cross(tail).try_normalize()?;
    Some(Quat::from_mat3(&Mat3::from_cols(right, normal, tail)).normalize())
}
