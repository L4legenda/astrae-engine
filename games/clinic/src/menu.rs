//! Main menu drawn with egui. The layout and colours follow the Bevy game's
//! `main_menu.rs`.

use egui::{Align2, Color32, FontId, Stroke, Vec2};

const BUTTON: Color32 = Color32::from_rgb(28, 33, 36);
const HOVERED: Color32 = Color32::from_rgb(43, 56, 59);
const PRESSED: Color32 = Color32::from_rgb(56, 82, 82);
const BORDER: Color32 = Color32::from_rgb(64, 77, 79);

#[derive(Default)]
pub struct MenuActions {
    pub start_game: bool,
    pub exit: bool,
    pub set_fullscreen: Option<bool>,
}

pub fn show(
    ctx: &egui::Context,
    settings_open: &mut bool,
    fullscreen: bool,
    sound_on: &mut bool,
    actions: &mut MenuActions,
) {
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) && *settings_open {
        *settings_open = false;
    }
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("main_menu_background"),
    ));
    painter.rect_filled(screen, 0.0, Color32::BLACK);
    let panel_width = 320.0f32.min(screen.width() * 0.9);
    egui::Area::new(egui::Id::unique("main_menu"))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .movable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(panel_width);
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 12.0);
            if *settings_open {
                if menu_button(
                    ui,
                    "Полный экран",
                    if fullscreen { "вкл" } else { "выкл" },
                    panel_width,
                ) {
                    actions.set_fullscreen = Some(!fullscreen);
                }
                if menu_button(
                    ui,
                    "Звук",
                    if *sound_on { "вкл" } else { "выкл" },
                    panel_width,
                ) {
                    *sound_on = !*sound_on;
                }
                if menu_button(ui, "Назад", "", panel_width) {
                    *settings_open = false;
                }
            } else {
                if menu_button(ui, "Начать игру", "", panel_width) {
                    actions.start_game = true;
                }
                if menu_button(ui, "Настройки", "", panel_width) {
                    *settings_open = true;
                }
                if menu_button(ui, "Выход", "", panel_width) {
                    actions.exit = true;
                }
            }
        });
}

fn menu_button(ui: &mut egui::Ui, caption: &str, value: &str, width: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 54.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    let pressed = response.is_pointer_button_down_on();
    let fill = if pressed {
        PRESSED
    } else if hovered {
        HOVERED
    } else {
        BUTTON
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, fill);
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0_f32, BORDER),
        egui::StrokeKind::Inside,
    );
    let text = if value.is_empty() {
        caption.to_owned()
    } else {
        format!("{caption}: {value}")
    };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(24.0),
        Color32::WHITE,
    );
    response.clicked()
}
