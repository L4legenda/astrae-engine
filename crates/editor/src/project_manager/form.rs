use super::{Action, Form, FormKind, Project, controls::row_surface, screen::compact_path};
use crate::{
    components::{
        button::Button,
        focus, icon,
        input::TextInput,
        modal::Modal,
        text::{self, TextWrap},
    },
    theme::{self, EDGE, ERROR, GOLD, MUTED, TEXT, WELL},
};
use egui::{Align, Layout, Rect, RichText, ScrollArea, Stroke, Ui, Vec2, vec2};
use std::path::Path;

impl Form {
    pub(super) fn show(&mut self, ctx: &egui::Context, logo: egui::TextureId) -> Option<Action> {
        let mut action = None;
        let creating = self.kind == FormKind::Create;
        let title = if creating {
            "Новый проект"
        } else {
            "Открыть проект"
        };
        let id = egui::Id::new("project_manager_form");
        let now = ctx.input(|i| i.time);
        let elapsed = (now - *self.opened_at.get_or_insert(now)) as f32;
        let remaining = |duration: f32| (1. - elapsed / duration).clamp(0., 1.).powi(3);
        if elapsed < 0.28 {
            ctx.request_repaint();
        }
        let width = (ctx.content_rect().width() * 0.94 - 50.).clamp(260., 590.);
        let modal = Modal::new(id, width)
            .spacing(9.)
            .fade_in(true)
            .offset(vec2(0., 16. * remaining(0.28)))
            .backdrop_alpha((166. * (1. - remaining(0.18))) as u8)
            .show(ctx, |ui| {
                ui.style_mut().visuals.selection.stroke.color = TEXT;
                let (header, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 30.), egui::Sense::hover());
                egui::Image::new((logo, Vec2::splat(30.)))
                    .paint_at(ui, Rect::from_min_size(header.min, Vec2::splat(30.)));
                ui.painter().text(
                    header.left_center() + vec2(40., 0.),
                    egui::Align2::LEFT_CENTER,
                    title,
                    egui::FontId::proportional(21.),
                    TEXT,
                );
                if ui
                    .place(
                        Rect::from_center_size(
                            header.right_center() - vec2(15., 0.),
                            Vec2::splat(30.),
                        ),
                        Button::new("Закрыть").icon(theme::Icon::Close, false),
                    )
                    .clicked()
                {
                    action = Some(Action::Dismiss);
                }
                ui.add_space(8.);
                let editing = self.picker.is_none();
                let focused = ui.memory(|memory| memory.focused());
                let mut default_submit = focused.is_none();
                ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() * 0.94 - 146.).max(100.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add_enabled_ui(editing, |ui| {
                            ui.set_width(ui.available_width() - 8.);
                            if creating {
                                ui.label(RichText::new("Название").size(13.).color(TEXT));
                                let mut name = TextInput::new(&mut self.name, "Название").show(ui);
                                focus::ring(ui, &name.response);
                                default_submit |= focused == Some(name.response.id);
                                if name.response.changed() {
                                    self.error = None;
                                }
                                if self.focus && !ui.is_sizing_pass() {
                                    self.focus = false;
                                    focus::select_all(ctx, &mut name, self.name.chars().count());
                                }
                                ui.add_space(6.);
                                self.templates(ui);
                                ui.add_space(6.);
                            }
                            ui.label(
                                RichText::new(if creating {
                                    "Папка"
                                } else {
                                    "Папка или файл проекта"
                                })
                                .size(13.)
                                .color(TEXT),
                            );
                            ui.horizontal(|ui| {
                                let field = ui.add_sized(
                                    [
                                        ui.available_width() - if creating { 116. } else { 200. },
                                        36.,
                                    ],
                                    TextInput::new(
                                        &mut self.path,
                                        if creating {
                                            "Путь к папке"
                                        } else {
                                            "Путь к папке или project.astraengine"
                                        },
                                    ),
                                );
                                focus::ring(ui, &field);
                                default_submit |= focused == Some(field.id);
                                if field.changed() {
                                    self.error = None;
                                }
                                if !creating && self.focus && !ui.is_sizing_pass() {
                                    self.focus = false;
                                    field.request_focus();
                                }
                                if ui
                                    .add_sized(
                                        [if creating { 108. } else { 92. }, 30.],
                                        Button::new(if creating {
                                            "Выбрать…"
                                        } else {
                                            "Папка…"
                                        })
                                        .icon(theme::Icon::Open, true),
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::Browse {
                                        project_file: false,
                                    });
                                }
                                if !creating
                                    && ui
                                        .add_sized(
                                            [92., 30.],
                                            Button::new("Файл…").icon(theme::Icon::File, true),
                                        )
                                        .clicked()
                                {
                                    action = Some(Action::Browse { project_file: true });
                                }
                            });
                            if creating {
                                self.subfolder_toggle(ui);
                                if self.subfolder
                                    && let Ok(path) =
                                        Project::destination(Path::new(&self.path), &self.name)
                                {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(compact_path(&path))
                                                .size(12.)
                                                .color(MUTED),
                                        )
                                        .truncate(),
                                    );
                                }
                            }
                        });
                        if let Some(error) = &self.error {
                            ui.colored_label(ERROR, error);
                        }
                    });
                ui.add_space(8.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let enter = editing
                        && default_submit
                        && ctx.input(|input| input.key_pressed(egui::Key::Enter));
                    let submit = ui
                        .add_enabled_ui(editing, |ui| {
                            ui.add_sized(
                                [if editing { 99. } else { 148. }, 30.],
                                Button::new(if !editing {
                                    "Выбор пути…"
                                } else if creating {
                                    "Создать"
                                } else {
                                    "Открыть"
                                })
                                .icon(
                                    if creating {
                                        theme::Icon::Plus
                                    } else {
                                        theme::Icon::Open
                                    },
                                    true,
                                )
                                .primary()
                                .keyboard_activation(enter),
                            )
                        })
                        .inner;
                    if submit.clicked() || enter {
                        action = Some(Action::Submit);
                    }
                    if ui.add_sized([76., 30.], Button::new("Отмена")).clicked() {
                        action = Some(Action::Dismiss);
                    }
                });
            });
        if modal.should_close() {
            return Some(Action::Dismiss);
        }
        action
    }
    fn templates(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            let width = (ui.available_width() - 12.) * 0.5;
            for (starter, icon, title, description) in [
                (false, theme::Icon::Camera, "Пустой", "Только камера"),
                (
                    true,
                    theme::Icon::Box,
                    "3D-сцена",
                    "Куб, два персонажа, камера и свет",
                ),
            ] {
                let response = ui.allocate_response(vec2(width, 101.), egui::Sense::click());
                if response.clicked() {
                    self.starter = starter;
                }
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::RadioButton,
                        ui.is_enabled(),
                        self.starter == starter,
                        title,
                    )
                });
                let rect =
                    response
                        .rect
                        .translate(row_surface(ui, &response, self.starter == starter));
                icon::paint_rect(
                    ui,
                    icon,
                    TEXT,
                    Rect::from_min_size(rect.min + Vec2::splat(17.), Vec2::splat(15.)),
                );
                for (y, text, color) in [(49., title, TEXT), (75., description, MUTED)] {
                    text::paint(
                        ui,
                        Rect::from_min_size(rect.min + vec2(17., y - 10.), vec2(width - 30., 20.)),
                        text,
                        13.,
                        color,
                        TextWrap::SingleLine,
                    );
                }
            }
        });
    }
    fn subfolder_toggle(&mut self, ui: &mut Ui) {
        let check = ui.allocate_response(vec2(164., 28.), egui::Sense::click());
        if check.clicked() {
            self.subfolder = !self.subfolder;
            self.error = None;
        }
        check.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Checkbox,
                ui.is_enabled(),
                self.subfolder,
                "Подпапка проекта",
            )
        });
        let square =
            Rect::from_center_size(check.rect.left_center() + vec2(8., 0.), Vec2::splat(16.));
        ui.painter().rect(
            square,
            3.,
            WELL,
            Stroke::new(
                1.0_f32,
                if check.hovered() || check.has_focus() {
                    GOLD
                } else {
                    EDGE
                },
            ),
            egui::StrokeKind::Inside,
        );
        if self.subfolder {
            ui.painter().rect_filled(square.shrink(4.), 1., GOLD);
        }
        ui.painter().text(
            check.rect.left_center() + vec2(25., 0.),
            egui::Align2::LEFT_CENTER,
            "Подпапка проекта",
            egui::FontId::proportional(13.),
            TEXT,
        );
    }
}
