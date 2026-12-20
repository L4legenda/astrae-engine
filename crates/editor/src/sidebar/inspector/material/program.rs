//! Keep the draft in the UI until the user applies a validated snippet.
//! Editing a broken draft must never change a document, its undo stack or the GPU.
use super::*;
use crate::theme::{EDGE, MUTED, WELL};

const EXAMPLES: [(&str, &str); 5] = [
    (
        "Полосы по UV",
        "let band = 0.5 + 0.5 * sin(uv.x * 64.0 * k.x);\nm.color = mix(m.color, tint, band);",
    ),
    (
        "Контур Френеля",
        "let edge = 1.0 - abs(dot(view, m.normal));\nm.emission += tint * pow(edge, 3.0) * k.x;",
    ),
    (
        "Краска по маске",
        "let weight = clamp(mask.r * k.x, 0.0, 1.0);\nm.color = mix(m.color, tint, weight);",
    ),
    (
        "Градиент по высоте",
        "let h = clamp(position.y * k.x + 0.5, 0.0, 1.0);\nm.color = mix(m.color, tint, h);",
    ),
    (
        "Пульсация",
        "let pulse = sin(time * k.x * 3.0) * 0.5 + 0.5;\nm.emission += tint * pulse * k.y;",
    ),
];

#[derive(Clone, Default)]
struct Draft {
    saved: String,
    code: String,
    error: Option<String>,
}

impl Draft {
    fn check(&mut self) -> bool {
        self.error = astrae_render::pbr::validate_material_shader(&self.code)
            .err()
            .map(|err| err.to_string());
        self.error.is_none()
    }
}

pub(super) fn show(
    ui: &mut Ui,
    shader: &mut MaterialShader,
    query: &str,
    mask: impl FnOnce(&mut Ui),
) -> bool {
    feature(
        ui,
        "Шейдер WGSL",
        "программа код пользовательский эффект параметры shader custom material fragment маска rgba mask",
        query,
        &mut shader.enabled,
        |ui| {
            let key = ui.scope_id().with("surface-shader-draft");
            let mut draft = ui
                .data_mut(|d| d.remove_temp::<Draft>(key))
                .filter(|draft| draft.saved == shader.code)
                .unwrap_or_else(|| {
                    let mut value = Draft {
                        saved: shader.code.clone(),
                        code: shader.code.clone(),
                        error: None,
                    };
                    if !value.code.is_empty() {
                        value.check();
                    }
                    value
                });
            let examples = dropdown(ui, "Примеры", "Вставить пример", Some(Icon::Sliders));
            menu::popup(&examples).show(|ui| {
                ui.set_width(examples.rect.width());
                for (name, code) in EXAMPLES {
                    if ui.selectable_label(false, name).clicked() {
                        draft.code = code.into();
                        draft.error = None;
                        ui.close();
                    }
                }
            });
            let editor = egui::TextEdit::multiline(&mut draft.code)
                .font(egui::FontId::monospace(12.))
                .hint_text("m.color = tint * k.x;")
                .desired_width(ui.available_width())
                .desired_rows(5)
                .char_limit(8192)
                .frame(
                    egui::Frame::new()
                        .fill(WELL)
                        .corner_radius(5.)
                        .stroke(egui::Stroke::new(1., EDGE))
                        .inner_margin(6),
                );
            if ui.add(editor).changed() {
                draft.error = None;
            }
            if draft.code != draft.saved {
                if action(ui, "Проверить и применить", Icon::Check).clicked() && draft.check()
                {
                    shader.code.clone_from(&draft.code);
                    draft.saved.clone_from(&draft.code);
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Отменить правки кода").size(12.).color(MUTED),
                        )
                        .frame(false),
                    )
                    .clicked()
                {
                    draft.code.clone_from(&draft.saved);
                    draft.check();
                }
            }
            if let Some(error) = &draft.error {
                ui.add(egui::Label::new(RichText::new(error).size(12.).color(AMBER)).wrap());
            }
            ui.data_mut(|d| d.insert_temp(key, draft));
            mask(ui);
            color(ui, "tint", &mut shader.tint, [1.; 3]);
            for (name, value) in ["k.x", "k.y", "k.z", "k.w"]
                .into_iter()
                .zip(&mut shader.parameters)
            {
                number(ui, name, value, 1., 0.01, -10000. ..=10000.);
            }
            section(ui, "Справка по коду", "", "", false, |ui| {
                note(
                    ui,
                    "Код выполняется после чтения карт и до расчёта света. Доступны uv, uv2, position, world, view, time в секундах, tint, k, vertex_color и mask. Маска RGBA читается по UV1, при отсутствии карты все её каналы равны 1.",
                );
                note(
                    ui,
                    "Изменяйте m.color, m.normal, m.emission, m.metallic, m.roughness, m.occlusion и m.alpha. Для прозрачности выберите режим «Альфа».",
                );
                note(
                    ui,
                    "Допускаются выражения, локальные переменные и условия WGSL. Циклы и объявления ресурсов недоступны.",
                );
            });
        },
    )
}

#[test]
fn shader_presets_compile() {
    for (_, code) in EXAMPLES {
        astrae_render::pbr::validate_material_shader(code).unwrap();
    }
}
