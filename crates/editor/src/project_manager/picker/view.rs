use super::{Entry, Kind, Outcome, Picker};
use crate::{
    components::{
        button::Button,
        focus, icon,
        input::{self, SearchStyle, TextInput},
        menu,
        modal::Modal,
        region,
        text::{self, TextWrap},
    },
    project_manager::{controls::row_surface, screen::compact_path},
    theme::{EDGE, ERROR, GOLD, Icon, MUTED, TEXT, WELL},
};
use egui::{
    Align2, Context, FontId, Id, Key, Modifiers, Rect, Response, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2, vec2,
};

fn line(ui: &mut Ui, height: f32) -> Rect {
    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover())
        .0
}

fn box_at(rect: Rect, x: f32, size: f32) -> Rect {
    Rect::from_center_size(rect.left_center() + vec2(x, 0.), Vec2::splat(size))
}

fn item(ui: &mut Ui, name: &str, image: Icon, selected: bool, kind: Option<Kind>) -> Response {
    let height = if kind.is_some() { 40. } else { 34. };
    let r = ui.allocate_response(vec2(ui.available_width(), height), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name));
    let area = r.rect.translate(row_surface(ui, &r, selected));
    focus::ring(ui, &r);
    let special = matches!(kind, Some(Kind::Manifest | Kind::Project));
    icon::paint(
        ui,
        image,
        if selected || special { GOLD } else { MUTED },
        area.left_center() + vec2(19., 0.),
        17.,
    );
    let mut right = 10.;
    if let Some(kind) = kind {
        if selected || kind != Kind::Manifest {
            icon::paint(
                ui,
                if selected { Icon::Check } else { Icon::Forward },
                if selected { GOLD } else { MUTED },
                area.right_center() - vec2(17., 0.),
                14.,
            );
        }
        right = 34.;
        if area.width() > 320. {
            let label = match kind {
                Kind::Manifest => "Файл проекта",
                Kind::Project => "Проект",
                Kind::Folder => "Папка",
            };
            ui.painter().text(
                area.right_center() - vec2(right, 0.),
                Align2::RIGHT_CENTER,
                label,
                FontId::proportional(12.),
                if special { GOLD } else { MUTED },
            );
            right += 100.;
        }
    }
    text::paint(
        ui,
        area.with_min_x(area.left() + 36.)
            .with_max_x(area.right() - right),
        name,
        14.,
        if selected { GOLD } else { TEXT },
        TextWrap::SingleLine,
    );
    r
}

impl Picker {
    pub(in crate::project_manager) fn show(&mut self, ctx: &Context) -> Outcome {
        self.poll();
        if self.loading.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
        let size = ctx.content_rect().size();
        let width = (size.x - 72.).clamp(290., 820.);
        let id = Id::unique("project_path_picker");
        let mut outcome = Outcome::Pending;
        let modal = Modal::new(id, width)
            .margin(18)
            .spacing(12.)
            .fade_in(true)
            .show(ctx, |ui| {
                ui.style_mut().visuals.selection.stroke.color = TEXT;
                let bar = line(ui, 32.);
                let title = if self.opening {
                    "Выбор проекта"
                } else {
                    "Выбор папки"
                };
                icon::paint(ui, Icon::Open, GOLD, bar.left_center() + vec2(12., 0.), 22.);
                ui.painter().text(
                    bar.left_center() + vec2(34., 0.),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(20.),
                    TEXT,
                );
                if ui
                    .place(
                        box_at(bar, width - 15., 30.),
                        Button::new("Закрыть").icon(Icon::Close, false),
                    )
                    .clicked()
                {
                    outcome = Outcome::Cancel;
                }
                if self.ready() {
                    let wide = width >= 415.;
                    let slot = bar
                        .with_max_x(bar.right() - 44.)
                        .with_min_x(bar.right() - if wide { 190. } else { 76. });
                    if ui
                        .place(slot, Button::new("Новая папка").icon(Icon::Plus, wide))
                        .clicked()
                    {
                        self.creating = Some(String::new());
                        self.error = None;
                        self.focus_name = true;
                    }
                }
                self.navigation(ui, id);
                let reserve = if width < 495. { 272. } else { 222. };
                let height = (size.y - reserve).clamp(70., 364.);
                let area = line(ui, height);
                let main = if width >= 540. {
                    let side = area.with_max_x(area.left() + 166.);
                    let mut rail = region::top_down(ui, "places", side);
                    rail.spacing_mut().item_spacing.y = 4.;
                    self.quick_access(&mut rail, false);
                    area.with_min_x(side.right() + 14.)
                } else {
                    area
                };
                ui.painter()
                    .rect(main, 8., WELL, Stroke::new(1., EDGE), StrokeKind::Inside);
                let mut list = region::top_down(ui, "files", main.shrink(6.));
                list.spacing_mut().item_spacing.y = 2.;
                if self.loading.is_some() {
                    list.painter().text(
                        main.center(),
                        Align2::CENTER_CENTER,
                        "Загрузка…",
                        FontId::proportional(14.),
                        MUTED,
                    );
                } else if let Some(result) = self.entries(&mut list, id) {
                    outcome = result;
                }

                let footer = line(ui, 36.);
                if self.creating.is_some() {
                    self.new_folder(ui, footer);
                } else {
                    let choice = self.choice();
                    let submit = footer.with_min_x(footer.right() - 88.);
                    let cancel = footer
                        .with_min_x(submit.left() - 98.)
                        .with_max_x(submit.left() - 10.);
                    if width >= 460. {
                        let label = footer.with_max_x(cancel.left() - 12.);
                        let (name, color) = if let Some(error) = &self.error {
                            (error.clone(), ERROR)
                        } else if let Some(path) = &choice {
                            (compact_path(path), MUTED)
                        } else {
                            (String::new(), MUTED)
                        };
                        text::paint(ui, label, &name, 13., color, TextWrap::SingleLine);
                        ui.interact(label, id.with("selection"), Sense::hover())
                            .on_hover_text(name);
                    }
                    if ui.place(cancel, Button::dialog("Отмена", false)).clicked() {
                        outcome = Outcome::Cancel;
                    }
                    let mut submit_ui = region::top_down(ui, "choose", submit);
                    let navigate = self.opening
                        && self
                            .selected
                            .is_some_and(|i| self.dir.entries[i].kind == Kind::Folder);
                    if submit_ui
                        .add_enabled(
                            choice.is_some(),
                            Button::dialog(
                                if navigate {
                                    "Перейти"
                                } else {
                                    "Выбрать"
                                },
                                true,
                            ),
                        )
                        .clicked()
                        && let Some(path) = choice
                    {
                        if navigate {
                            self.load(path, false, false);
                        } else {
                            outcome = Outcome::Choose(path);
                        }
                    }
                }
                if (width < 460. || self.creating.is_some())
                    && let Some(error) = &self.error
                {
                    ui.colored_label(ERROR, error);
                }
            });
        if modal.should_close() {
            if self.creating.take().is_some() {
                self.error = None;
            } else {
                return Outcome::Cancel;
            }
        }
        outcome
    }

    fn quick_access(&mut self, ui: &mut Ui, popup: bool) {
        let mut target = None;
        ScrollArea::vertical().show(ui, |ui| {
            let label = line(ui, 26.);
            ui.painter().text(
                label.left_center() + vec2(9., 0.),
                Align2::LEFT_CENTER,
                "Быстрый доступ",
                FontId::proportional(12.),
                MUTED,
            );
            for p in &self.places {
                if item(ui, &p.title, p.icon, p.path == self.dir.path, None)
                    .on_hover_text(p.path.display().to_string())
                    .clicked()
                {
                    target = Some(p.path.clone());
                }
            }
        });
        if let Some(path) = target {
            if popup {
                ui.close();
            }
            self.load(path, false, false);
        }
    }

    fn navigation(&mut self, ui: &mut Ui, id: Id) {
        let bar = line(ui, 36.);
        let width = bar.width();
        let address_id = id.with("address");
        let search_id = id.with("search");
        let editing = ui.memory(|m| m.has_focus(address_id) || m.has_focus(search_id))
            || self.creating.is_some();
        let go_back = region::top_down(ui, "back", box_at(bar, 15., 30.))
            .add_enabled(
                !self.history.is_empty(),
                Button::new("Назад").icon(Icon::Back, false),
            )
            .clicked();
        if go_back && let Some(path) = self.history.last() {
            self.load(path.clone(), true, false);
        }
        let up = region::top_down(ui, "parent", box_at(bar, 49., 30.))
            .add_enabled(
                self.dir.path.parent().is_some(),
                Button::new("На уровень выше").icon(Icon::Up, false),
            )
            .clicked()
            || (!editing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace)));
        if up && let Some(parent) = self.dir.path.parent() {
            self.load(parent.to_owned(), false, false);
        }
        let compact = width < 540.;
        if compact {
            let r = ui.place(
                box_at(bar, 83., 30.),
                Button::new("Быстрый доступ").icon(Icon::Monitor, false),
            );
            menu::popup(&r).show(|ui| {
                ui.set_width(190.);
                ui.set_max_height((ui.ctx().content_rect().height() - 156.).clamp(84., 360.));
                self.quick_access(ui, true);
            });
        }
        let separate = width < 495.;
        let search = if separate {
            line(ui, 36.)
        } else {
            bar.with_min_x(bar.right() - width * 0.29)
        };
        let path = bar
            .with_min_x(bar.left() + if compact { 108. } else { 74. })
            .with_max_x(if separate {
                bar.right()
            } else {
                search.left() - 10.
            });
        let mut child = region::top_down(ui, "path", path);
        if self.loading.is_some() {
            child.disable();
        }
        let mut edit = TextInput::new(&mut self.address, "Путь к папке")
            .id(address_id)
            .show(&mut child);
        focus::ring(ui, &edit.response);
        if edit.response.changed() {
            self.error = None;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::L)) {
            focus::select_all(ui.ctx(), &mut edit, self.address.chars().count());
        }
        if edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let raw = self.address.trim().trim_matches('"');
            if !raw.is_empty() {
                let path = self.dir.path.join(raw);
                let path = std::path::absolute(&path).unwrap_or(path);
                self.load(path, false, false);
            }
        }
        let result = input::search(
            ui,
            search,
            &mut self.query,
            "Поиск в папке",
            search_id,
            SearchStyle::Manager,
        );
        if result.changed || result.cleared {
            self.selected = None;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            result.response.request_focus();
        }
    }

    fn entries(&mut self, ui: &mut Ui, id: Id) -> Option<Outcome> {
        let query = self.query.trim().to_lowercase();
        let matches: Vec<_> = self
            .dir
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| query.is_empty() || e.name.to_lowercase().contains(&query))
            .collect();
        if matches.is_empty() {
            let label = if !self.loaded {
                "Папка недоступна"
            } else if query.is_empty() {
                "Здесь нет подпапок"
            } else {
                "Ничего не найдено"
            };
            ui.painter().text(
                ui.max_rect().center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(14.),
                MUTED,
            );
            return None;
        }
        let mut enter = None;
        let mut reveal = None;
        if self.creating.is_none() && !ui.memory(|m| m.has_focus(id.with("address"))) {
            let step = ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::ArrowDown) as i32
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as i32
            });
            if step != 0 {
                let index = matches
                    .iter()
                    .position(|(n, _)| Some(*n) == self.selected)
                    .map_or(0, |n| {
                        n.saturating_add_signed(step as isize)
                            .min(matches.len() - 1)
                    });
                self.selected = Some(matches[index].0);
                reveal = Some(index);
            }
        }
        if self.creating.is_none()
            && ui.memory(|m| m.focused().is_none() || m.has_focus(id.with("search")))
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            enter = self.selected.or(Some(matches[0].0));
        }
        let mut scroll = ScrollArea::vertical().id_salt((&self.dir.path, &self.query));

        if let Some(index) = reveal {
            scroll = scroll.vertical_scroll_offset(
                (index as f32 * 42. - ui.max_rect().height() * 0.5).max(0.),
            );
        }
        scroll.show_rows(ui, 40., matches.len(), |ui, rows| {
            for row in rows {
                let (i, entry) = matches[row];
                let image = match entry.kind {
                    Kind::Manifest => Icon::File,
                    Kind::Project => Icon::Box,
                    Kind::Folder => Icon::Folder,
                };
                let r = item(
                    ui,
                    &entry.name,
                    image,
                    self.selected == Some(i),
                    Some(entry.kind),
                )
                .on_hover_text(entry.path.display().to_string());
                if r.clicked() {
                    self.selected = Some(i);
                }
                if r.double_clicked()
                    || (r.has_focus() && r.clicked() && ui.input(|i| i.key_pressed(Key::Enter)))
                {
                    enter = Some(i);
                }
            }
        });
        if let Some(i) = enter {
            let Entry { kind, path, .. } = &self.dir.entries[i];
            if *kind == Kind::Manifest {
                return Some(Outcome::Choose(path.clone()));
            }
            self.load(path.clone(), false, false);
        }
        None
    }

    fn new_folder(&mut self, ui: &mut Ui, footer: Rect) {
        let name = self.creating.as_mut().unwrap();
        let mut child =
            region::top_down(ui, "new-folder", footer.with_max_x(footer.right() - 154.));
        let mut edit = TextInput::new(name, "Название папки").show(&mut child);
        if self.focus_name {
            focus::select_all(ui.ctx(), &mut edit, 0);
            self.focus_name = false;
        }
        focus::ring(ui, &edit.response);
        let confirm = edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if ui
            .place(
                box_at(footer, footer.width() - 131., 30.),
                Button::new("Отмена").icon(Icon::Close, false),
            )
            .clicked()
        {
            self.creating = None;
            self.error = None;
        } else if ui
            .place(
                footer.with_min_x(footer.right() - 102.),
                Button::dialog("Создать", true),
            )
            .clicked()
            || confirm
        {
            self.create_folder();
        }
    }
}
