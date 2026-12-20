//! egui presentation of the dialogue overlay, matching the Bevy game's
//! right-side transcript panel, typewriter text, portraits and choices.

use std::collections::HashMap;
use std::path::Path;

use egui::text::LayoutJob;
use egui::{
    Color32, FontId, Label, Response, RichText, TextFormat, TextureHandle, TextureOptions, Ui,
};

use super::runtime::{DialogueAction, DialogueCharacter, DialoguePhase, DialogueState};

const WIDTH: f32 = 1920.0;
const HEIGHT: f32 = 1080.0;
const PANEL_LEFT: f32 = WIDTH * 0.65;
const PANEL_WIDTH: f32 = WIDTH * 0.295;
const PANEL_RIGHT: f32 = PANEL_LEFT + PANEL_WIDTH;
const CURRENT: Color32 = Color32::from_rgb(237, 242, 235);
const OPTION: Color32 = Color32::from_rgb(240, 92, 46);
const PLAYER_HISTORY: Color32 = Color32::from_rgba_premultiplied(43, 92, 83, 184);
const OTHER_HISTORY: Color32 = Color32::from_rgba_premultiplied(95, 107, 101, 184);
const DIALOGUE_SOUNDS: [&str; 5] = [
    "dialogue/audio/dialog_open.ogg",
    "dialogue/audio/dialog_close.ogg",
    "dialogue/audio/dialog_type.ogg",
    "dialogue/audio/dialog_hover.ogg",
    "dialogue/audio/dialog_select.ogg",
];

#[derive(Default)]
struct PortraitFade {
    art: Option<DialogueCharacter>,
    visible: bool,
    from: f32,
    elapsed: f32,
    alpha: f32,
}

impl PortraitFade {
    const DURATION: f32 = 0.35;

    fn advance(&mut self, character: Option<&DialogueCharacter>, dt: f32) {
        let portrait = character.filter(|person| person.portrait.is_some());
        if self.visible != portrait.is_some() {
            self.visible = portrait.is_some();
            self.from = self.alpha;
            self.elapsed = 0.0;
        }
        if let Some(art) = portrait
            && self.art.as_ref() != Some(art)
        {
            self.art = Some(art.clone());
        }
        self.elapsed = (self.elapsed + dt).min(Self::DURATION);
        let t = self.elapsed / Self::DURATION;
        self.alpha = if self.visible {
            1.0 - (1.0 - self.from) * (1.0 - t).powi(3)
        } else {
            self.from * (1.0 - t * t)
        };
    }
}

pub struct DialogueView {
    root: std::path::PathBuf,
    background: Option<TextureHandle>,
    fade: PortraitFade,
    portraits: HashMap<String, TextureHandle>,
    hovered: Option<egui::Id>,
    pub hover_started: bool,
}

impl DialogueView {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            background: None,
            fade: PortraitFade::default(),
            portraits: HashMap::new(),
            hovered: None,
            hover_started: false,
        }
    }

    fn texture(&self, ctx: &egui::Context, path: &str) -> Option<TextureHandle> {
        let color = crate::ui::load_color_image(&self.root, path, 2048)?;
        Some(ctx.load_texture(path, color, TextureOptions::LINEAR))
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        if self.background.is_none() {
            self.background = self.texture(ctx, "dialogue/art/background.png");
        }
        if let Some(art) = &self.fade.art {
            for path in [
                art.portrait.as_deref(),
                Some(art.frame.as_deref().unwrap_or("dialogue/art/frame.png")),
            ]
            .into_iter()
            .flatten()
            {
                if !self.portraits.contains_key(path)
                    && let Some(texture) = self.texture(ctx, path)
                {
                    self.portraits.insert(path.to_owned(), texture);
                }
            }
        }
    }

    // Run with the simulation clock, including headless and fixed-step play.
    pub fn advance(&mut self, state: &DialogueState, dt: f32) {
        if state.is_active() {
            self.fade.advance(state.current_character(), dt);
        } else if self.fade.art.is_some() {
            self.fade = PortraitFade::default();
        }
    }

    fn draw_portrait(&self, painter: &egui::Painter, origin: egui::Pos2, scale: f32) {
        let Some(art) = &self.fade.art else {
            return;
        };
        let alpha = self.fade.alpha;
        if alpha <= 0.001 {
            return;
        }
        let Some(picture) = art
            .portrait
            .as_ref()
            .and_then(|path| self.portraits.get(path))
        else {
            return;
        };
        let frame = self
            .portraits
            .get(art.frame.as_deref().unwrap_or("dialogue/art/frame.png"));
        let native = frame.map_or(egui::vec2(247.0, 395.0), TextureHandle::resolution_vec2);
        let [w, h] = art.frame_size;
        let size = if w > 0.0 && h > 0.0 {
            egui::vec2(w, h)
        } else {
            native
        };
        let lift = if art.appear_lift > 0.0 {
            art.appear_lift
        } else {
            12.0
        };
        let top = size.y * 0.5 + lift * (1.0 - self.fade.elapsed / PortraitFade::DURATION);
        let bounds = egui::Rect::from_min_size(
            origin + egui::vec2(PANEL_LEFT - 246.0, top) * scale,
            size * scale,
        );
        let factor = bounds.size() / native;
        let [left, top, right, bottom] = art.frame_insets;
        let image_rect = egui::Rect::from_min_max(
            bounds.min + egui::vec2(left, top) * factor,
            bounds.max - egui::vec2(right, bottom) * factor,
        );
        if image_rect.is_positive() {
            let mut tint = art.tint;
            tint[3] *= alpha;
            painter.image(
                picture.id(),
                image_rect,
                centered_crop(picture.resolution_vec2(), image_rect.size()),
                tint_color(tint),
            );
            painter.rect_stroke(
                image_rect.shrink(2.0 * scale),
                0.0,
                egui::Stroke::new(scale, tint_color([0.219, 0.741, 0.694, 0.298 * alpha])),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(frame) = frame {
            painter.image(
                frame.id(),
                bounds,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                Color32::from_white_alpha((255.0 * alpha) as u8),
            );
        }
    }

    /// Draw the dialogue overlay and return the actions generated by the UI.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        state: &DialogueState,
        actions: &mut Vec<DialogueAction>,
    ) {
        let previous = self.hovered.take();
        self.hover_started = false;
        if !state.is_active() {
            return;
        }
        self.ensure_textures(ctx);
        let screen = ctx.content_rect();
        if screen.width() <= 0.0 || screen.height() <= 0.0 {
            return;
        }
        let scale = (screen.width() / WIDTH).min(screen.height() / HEIGHT);
        let offset = egui::pos2(
            (screen.width() - WIDTH * scale) * 0.5,
            (screen.height() - HEIGHT * scale) * 0.5,
        );
        let point = |x: f32, y: f32| egui::pos2(offset.x + x * scale, offset.y + y * scale);
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
            egui::Rect::from_min_max(point(x0, y0), point(x1, y1))
        };
        egui::Area::new(egui::Id::unique("dialogue_overlay"))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .movable(false)
            .fixed_pos(egui::Pos2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_clip_rect(screen);
                let painter = ui.painter().clone();
                painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(2, 5, 5, 87));
                let panel = rect(PANEL_LEFT, 0.0, PANEL_RIGHT, HEIGHT);
                let panel_painter = painter.with_clip_rect(panel);
                if let Some(background) = &self.background {
                    let image = rect(PANEL_LEFT - 31.3, 0.0, PANEL_LEFT - 31.3 + 629.0, HEIGHT);
                    panel_painter.image(
                        background.id(),
                        image,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }

                self.draw_portrait(&painter, offset, scale);

                // Transcript panel.
                let transcript = rect(PANEL_LEFT + 58.0, 96.0, PANEL_RIGHT - 55.0, HEIGHT - 38.0);
                let font_size = 18.0 * scale;
                ui.scope_builder(egui::UiBuilder::new().max_rect(transcript), |ui| {
                    ui.set_width(transcript.width());
                    ui.set_height(transcript.height());
                    egui::ScrollArea::vertical()
                        .id_salt("dialogue_scroll")
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.style_mut().interaction.selectable_labels = false;
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 16.0 * scale;
                                for entry in state.history().iter().rev() {
                                    let color = if entry.player {
                                        PLAYER_HISTORY
                                    } else {
                                        OTHER_HISTORY
                                    };
                                    let text = history_caption(&entry.speaker, &entry.text);
                                    ui.add(
                                        Label::new(
                                            RichText::new(text).size(font_size).color(color),
                                        )
                                        .wrap(),
                                    );
                                }
                                if let Some(line) = state.current_line() {
                                    let job = current_job(
                                        line,
                                        state.visible_characters(),
                                        scale,
                                        transcript.width(),
                                    );
                                    ui.add(Label::new(job).wrap());
                                }
                                let phase = state.phase();
                                if matches!(phase, DialoguePhase::Continue | DialoguePhase::Choices)
                                {
                                    ui.add_space(20.0 * scale);
                                    ui.spacing_mut().item_spacing.y = 4.0 * scale;
                                    if phase == DialoguePhase::Continue {
                                        let response =
                                            response_button(ui, 1, state.continue_caption(), scale);
                                        if response.hovered() {
                                            self.hovered = Some(response.id);
                                        }
                                        if response.clicked() {
                                            actions.push(DialogueAction::Advance);
                                        }
                                    } else {
                                        for (index, choice) in state.choices().iter().enumerate() {
                                            let response =
                                                response_button(ui, index + 1, &choice.text, scale);
                                            if response.hovered() {
                                                self.hovered = Some(response.id);
                                            }
                                            if response.clicked() {
                                                actions.push(DialogueAction::Choose(index));
                                            }
                                        }
                                    }
                                }
                            });
                        });
                });
            });
        self.hover_started = self.hovered.is_some() && self.hovered != previous;
    }
}

pub fn dialogue_sfx_paths() -> &'static [&'static str; 5] {
    &DIALOGUE_SOUNDS
}

fn history_caption(speaker: &str, text: &str) -> String {
    let name = if speaker.is_empty() {
        "...".to_owned()
    } else {
        speaker.to_uppercase()
    };
    format!("{name} —  {text}")
}

fn response_button(ui: &mut Ui, number: usize, text: &str, scale: f32) -> Response {
    let padding = ui.spacing().button_padding;
    let font = FontId::proportional(17.0 * scale);
    let wrap_width = (ui.available_width() - 2.0 * padding.x).max(1.0);
    let galley = ui
        .painter()
        .layout(format!("{number}. {text}"), font, OPTION, wrap_width);
    let size = galley.size() + 2.0 * padding;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(size.x, size.y.max(ui.spacing().interact_size.y)),
        egui::Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), galley.text())
    });
    let painter = ui.painter();
    let highlight_alpha = if response.is_pointer_button_down_on() {
        43
    } else if response.hovered() || response.has_focus() {
        24
    } else {
        0
    };
    if highlight_alpha != 0 {
        painter.rect_filled(
            rect,
            4.0 * scale,
            Color32::from_rgba_unmultiplied(240, 92, 46, highlight_alpha),
        );
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.min.x, rect.min.y),
            egui::pos2(rect.min.x + 2.0 * scale, rect.max.y),
        );
        painter.rect_filled(bar, 0.0, OPTION);
    }
    let text_pos = egui::pos2(
        rect.left() + padding.x,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, OPTION);
    response
}

fn current_job(
    line: &super::runtime::DialogueLine,
    visible: usize,
    scale: f32,
    wrap_width: f32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width.max(1.0);
    let font = FontId::proportional(18.0 * scale);
    let speaker = if line.speaker.is_empty() {
        "...".to_owned()
    } else {
        line.speaker.to_uppercase()
    };
    let base = TextFormat {
        font_id: font.clone(),
        color: CURRENT,
        ..Default::default()
    };
    job.append(&format!("{speaker} —  "), 0.0, base.clone());
    let mut remaining = visible;
    for (run, style) in astrae_dialogue::text::styled_runs(
        &line.text,
        &line.text_format,
        &line.text_spans,
        usize::MAX,
    ) {
        let size = if style.font_size == 17. {
            18.
        } else {
            style.font_size
        } * scale;
        let family = if style.bold {
            egui::FontFamily::Name("LiberationSansBold".into())
        } else {
            egui::FontFamily::Proportional
        };
        let color = style
            .color
            .map_or(CURRENT, |[r, g, b]| Color32::from_rgb(r, g, b));
        let split = run
            .char_indices()
            .nth(remaining)
            .map_or(run.len(), |(i, _)| i);
        remaining = remaining.saturating_sub(run.chars().count());
        let mut append = |text: &str, color: Color32| {
            if text.is_empty() {
                return;
            }
            let stroke = egui::Stroke::new(scale, color);
            job.append(
                text,
                0.,
                TextFormat {
                    font_id: FontId::new(size, family.clone()),
                    color,
                    italics: style.italic,
                    underline: if style.underline {
                        stroke
                    } else {
                        egui::Stroke::NONE
                    },
                    strikethrough: if style.strikethrough {
                        stroke
                    } else {
                        egui::Stroke::NONE
                    },
                    line_height: (!line.text_format.is_default())
                        .then_some(size * line.text_format.normalized().line_height),
                    ..base.clone()
                },
            );
        };
        append(&run[..split], color);
        let faded = if split > 0 && style.color == Some([224, 55, 51]) {
            color.gamma_multiply(0.4)
        } else {
            Color32::TRANSPARENT
        };
        append(&run[split..], faded);
    }
    job
}

fn centered_crop(image: egui::Vec2, target: egui::Vec2) -> egui::Rect {
    let ratio = target / image;
    egui::Rect::from_center_size(egui::pos2(0.5, 0.5), ratio / ratio.x.max(ratio.y))
}

fn tint_color(tint: [f32; 4]) -> Color32 {
    let [r, g, b, a] = tint.map(|channel| (channel.clamp(0.0, 1.0) * 255.0) as u8);
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput, Shape};

    #[test]
    fn portrait_crops_without_stretching_and_fades_even_when_interrupted() {
        let uv = centered_crop(egui::vec2(100.0, 100.0), egui::vec2(40.0, 80.0));
        assert_eq!(uv.min, egui::pos2(0.25, 0.0));
        assert_eq!(uv.max, egui::pos2(0.75, 1.0));
        let character = DialogueCharacter {
            portrait: Some("dialogue/art/stress.png".into()),
            ..Default::default()
        };
        let mut fade = PortraitFade::default();
        fade.advance(Some(&character), 0.175);
        assert!((fade.alpha - 0.875).abs() < 0.001);
        fade.advance(None, 0.175);
        assert!(fade.art.is_some() && (fade.alpha - 0.65625).abs() < 0.001);
        fade.advance(Some(&character), 0.35);
        assert_eq!(fade.alpha, 1.0);
        fade.advance(None, 0.35);
        assert_eq!(fade.alpha, 0.0);
    }

    #[test]
    fn choice_geometry_stays_fixed_on_hover_and_click() {
        let context = egui::Context::default();
        let texts = ["Продолжить", "Решить — и перейти к следующему пациенту"];
        let captions = [
            "1. Продолжить",
            "2. Решить — и перейти к следующему пациенту",
        ];
        let frame = |events| {
            let mut responses = Vec::new();
            let mut output = context.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(190.0);
                        for (index, text) in texts.iter().enumerate() {
                            responses.push(response_button(ui, index + 1, text, 1.0));
                        }
                    });
                },
            );
            output.textures_delta.clear();
            let positions: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|entry| match &entry.shape {
                    Shape::Text(text) if captions.contains(&text.galley.text()) => Some(text.pos),
                    _ => None,
                })
                .collect();
            assert_eq!(positions.len(), captions.len());
            (responses, positions)
        };
        let (idle, idle_positions) = frame(vec![]);
        let pos = idle[0].rect.center();
        let mouse = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let (hover, hover_positions) = frame(vec![Event::PointerMoved(pos)]);
        let (pressed, pressed_positions) = frame(vec![mouse(true)]);
        let (released, released_positions) = frame(vec![mouse(false)]);
        assert!(hover[0].hovered());
        assert!(pressed[0].is_pointer_button_down_on());
        assert!(released[0].clicked());
        for (responses, positions) in [
            (hover, hover_positions),
            (pressed, pressed_positions),
            (released, released_positions),
        ] {
            assert_eq!(positions, idle_positions);
            for (response, idle_response) in responses.iter().zip(&idle) {
                assert_eq!(response.rect, idle_response.rect);
            }
        }
    }

    #[test]
    fn clicking_continue_in_the_transcript_advances_the_dialogue() {
        let root = crate::test_assets_root();
        let mut view = DialogueView::new(&root);
        let mut state = DialogueState::default();
        let data = super::super::library(root).load("intro").unwrap();
        let mut events = Vec::new();
        state.apply(
            DialogueAction::Start {
                id: "intro".into(),
                data,
            },
            &mut events,
        );
        state.apply(DialogueAction::Advance, &mut events);
        assert_eq!(state.phase(), DialoguePhase::Continue);

        let context = egui::Context::default();
        let mut frame = |events| {
            let mut actions = Vec::new();
            let mut output = context.run_ui(
                RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(WIDTH, HEIGHT),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| view.show(ui.ctx(), &state, &mut actions),
            );
            output.textures_delta.clear();
            (output, actions)
        };
        frame(vec![]);
        let (idle, _) = frame(vec![]);
        let pos = idle
            .shapes
            .iter()
            .find_map(|entry| match &entry.shape {
                Shape::Text(text) if text.galley.text() == "1. Продолжить" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("Continue caption");
        let mouse = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(pos), mouse(true)]);
        let (_, actions) = frame(vec![mouse(false)]);
        assert!(matches!(actions.as_slice(), [DialogueAction::Advance]));
    }
}
