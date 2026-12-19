//! Controls in a Bevy dialogue card, laid out in its unscaled 360-point space.
use super::*;
use crate::components::icon;
use egui::Response;

pub(super) struct Controls<'a, 'b> {
    pub ui: &'a mut Ui,
    pub id: Id,
    pub card: &'a Card,
    pub assets: &'a mut Assets<'b>,
    pub actions: &'a mut Vec<Change>,
    pub selected: &'a mut u32,
    pub drag: &'a mut Option<motion::Drag>,
}

impl Controls<'_, '_> {
    fn label(&self, x: f32, y: f32, title: &str, size: f32, color: Color32) {
        widgets::label(
            self.ui,
            self.card.pt(x, y),
            Align2::LEFT_CENTER,
            title,
            size * self.card.z,
            color,
        );
    }
    fn click(&self, rect: Rect, key: impl std::hash::Hash) -> Response {
        self.ui.interact(rect, self.id.with(key), Sense::click())
    }
    fn header(&mut self, n: &DialogueNode) {
        let c = self.card;
        let (ui, z) = (&*self.ui, c.z);
        let mut end = 358.;
        if n.kind != NodeKind::Start {
            end -= 38.;
            let r = self.click(c.area(end, 2., 38., 42.), "trash");
            let name = format!("Удалить ноду #{}", n.id);
            widgets::header_plate(ui, &r, false, true, z);
            icon::paint(
                ui,
                Icon::Trash,
                if r.hovered() { theme::ERROR } else { MUTED },
                r.rect.center(),
                15. * z,
            );
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), &name)
            });
            if r.on_hover_text(name).clicked() {
                self.actions.push(Change::Delete(n.id));
            }
        }
        let mut label = match n.kind {
            NodeKind::Start => "НАЧАЛО".to_owned(),
            NodeKind::Line => format!("РЕПЛИКА #{}", n.id),
            NodeKind::Jump => format!("ДРУГОЙ ДИАЛОГ #{}", n.id),
            NodeKind::End => format!("ЗАВЕРШЕНИЕ #{}", n.id),
        };
        let font = widgets::strong(11.5 * z);
        if matches!(n.kind, NodeKind::Start | NodeKind::Line) {
            let mut reserved = 48.
                + ui.painter()
                    .layout_no_wrap(label.clone(), font.clone(), TEXT)
                    .size()
                    .x
                    / z;
            if reserved > 155. && !n.condition.is_empty() {
                label = format!("#{}", n.id);
                reserved = 140.;
            }
            let right = if n.kind == NodeKind::Start {
                346.
            } else {
                end - 6.
            };
            let r = condition::button(
                ui,
                self.id.with("condition"),
                c,
                reserved..=right,
                &n.condition,
                self.assets.catalog,
            );
            end = (r.rect.left() - c.rect.left()) / z - 6.;
            variables::anchor(ui, n.id, None, r.rect);
            if r.clicked() {
                self.actions
                    .push(Change::Menu(Popup::Condition(n.id, None)));
            }
        }
        let head = c.area(2., 2., end - 2., 42.);
        let header = ui.interact(head, self.id.with("header"), Sense::click_and_drag());
        widgets::header_plate(ui, &header, true, false, z);
        let ink = color(n.kind);
        icon::paint(ui, symbol(n.kind), ink, c.pt(23., 23.), 16. * z);
        widgets::clipped_font(ui, c.area(37., 8., end - 40., 30.), &label, font, ink);
        header.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, header.enabled(), &label)
        });
        if header.clicked() || header.drag_started() {
            *self.selected = n.id;
        }
        if header.dragged_by(PointerButton::Primary) {
            self.actions.push(Change::Move(
                n.id,
                header.drag_delta() / z,
                header.drag_started(),
            ));
        }
        let target = n.dialogue.as_ref().filter(|_| n.kind == NodeKind::Jump);
        if header.double_clicked() {
            if let Some(path) = target {
                self.actions.push(Change::Open(path.into()));
            } else {
                self.actions.push(Change::Focus(n.id));
            }
        }
        header
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text(if target.is_some() {
                "Двойной щелчок — открыть диалог"
            } else {
                "Перетащите ноду или дважды щёлкните, чтобы приблизить её"
            });
    }
    fn start(&mut self, d: &Dialogue, n: &DialogueNode) {
        let c = self.card;
        self.label(14., 63., "Название диалога", 12., MUTED);
        let mut title = d.title.clone();
        if widgets::field(
            &mut *self.ui,
            self.id.with("title"),
            c.area(14., 78., 332., 36.),
            &mut title,
            "Введите название",
            c.z,
            false,
        )
        .changed()
            && title != d.title
        {
            self.actions.push(Change::Title(title));
        }
        if title_error(&d.title) {
            self.label(
                14.,
                135.,
                "Укажите допустимое название файла",
                12.,
                theme::ERROR,
            );
        } else {
            self.route(n, 0, c.area(14., 121., 332., 30.));
        }
        for (i, choice) in n.choices.iter().enumerate().skip(1) {
            let y = c.output_y(n, i);
            widgets::clipped(
                self.ui,
                c.area(14., y - 15., 158., 30.),
                &choice.text,
                13. * c.z,
                TEXT,
            );
            self.route(n, i, c.area(178., y - 15., 168., 30.));
        }
    }
    fn route(&mut self, n: &DialogueNode, index: usize, rect: Rect) {
        let z = self.card.z;
        let r = self.click(rect, ("route", index));
        let next = n.output_target(index);
        let title = match next {
            Some(id) => format!("К ноде #{id}"),
            None if n.kind == NodeKind::Start => "Добавить реплику".to_string(),
            None => "Продолжение".to_string(),
        };
        let ink = if next.is_some() { MUTED } else { FOCUS };
        let icon = if next.is_some() {
            Icon::Forward
        } else {
            Icon::Plus
        };
        widgets::plate(self.ui, &r, 6. * z, false);
        let start = rect.left_center() + vec2(16., 0.) * z;
        icon::paint(self.ui, icon, ink, start, 14. * z);
        widgets::clipped(
            self.ui,
            rect.with_min_x(start.x + 13. * z),
            &title,
            12. * z,
            ink,
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), &title));
        if r.on_hover_text(if next.is_some() {
            "Показать следующую ноду"
        } else {
            "Создать реплику и сразу соединить"
        })
        .clicked()
        {
            self.actions.push(Change::Follow(n.id, index));
        }
    }
    fn speaker(&mut self, n: &DialogueNode) {
        let (ui, c, z) = (&*self.ui, self.card, self.card.z);
        self.label(14., 62., "Персонаж", 12., MUTED);
        let rect = c.area(14., 74., 332., 36.);
        let who = self.click(rect, "speaker");
        ui.painter().rect(
            rect,
            7. * z,
            CHROME,
            Stroke::new(z, EDGE),
            StrokeKind::Inside,
        );
        let ink = widgets::plate(ui, &who, 7. * z, false);
        let character = n
            .speaker
            .as_deref()
            .and_then(|path| self.assets.character(path));
        let portrait =
            character.and_then(|ch| ch.portraits.get(n.portrait).or(ch.portraits.first()));
        let avatar = portrait.map(|p| p.path.clone());
        let emotion = portrait.map(|p| p.label.clone()).unwrap_or_default();
        let name = character.map(|ch| ch.name.clone()).unwrap_or_default();
        if n.speaker.is_some() {
            self.assets
                .avatar(ui, c.area(21., 79., 26., 26.), avatar.as_deref(), &name);
        } else {
            icon::paint(ui, Icon::Person, MUTED, c.pt(33., 92.), 17. * z);
        }
        let (title, color) = if n.speaker.is_none() {
            ("Выбрать персонажа", MUTED)
        } else if name.is_empty() {
            ("Персонаж не найден", AMBER)
        } else {
            (name.as_str(), ink)
        };
        let right = if emotion.is_empty() {
            313.
        } else {
            let w = widgets::width(ui, &emotion, 12.).clamp(52., 114.);
            widgets::clipped(
                ui,
                c.area(319. - w, 74., w - 6., 36.),
                &emotion,
                12. * z,
                MUTED,
            );
            309. - w
        };
        widgets::clipped(
            ui,
            c.area(54., 74., right - 54., 36.),
            title,
            14. * z,
            color,
        );
        who.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, who.enabled(), title)
        });
        icon::paint(ui, Icon::Down, MUTED, c.pt(330., 92.), 14. * z);
        picker::anchor(ui, n.id, rect);
        if who.clicked() {
            self.actions.push(Change::Menu(Popup::Speaker(n.id)));
        }
        if !name.is_empty() {
            who.clone().on_hover_text(if emotion.is_empty() {
                name.clone()
            } else {
                format!("{name} · {emotion}")
            });
        }
        who.context_menu(|ui| {
            if let Some(path) = &n.speaker {
                if widgets::action(ui, "Открыть карточку персонажа", false).clicked()
                {
                    self.actions.push(Change::Open(path.into()));
                    ui.close();
                }
                if widgets::action(ui, "Сбросить персонажа", false).clicked() {
                    self.actions.push(Change::Speaker(n.id, None));
                    ui.close();
                }
            }
        });
    }
    fn text(&mut self, n: &DialogueNode) {
        let (ui, c, z) = (&*self.ui, self.card, self.card.z);
        let line = n.kind == NodeKind::Line;
        let top = if line { 116. } else { 56. };
        self.label(
            14.,
            top + 10.,
            if line {
                "Текст реплики"
            } else {
                "Подпись завершения"
            },
            12.,
            MUTED,
        );
        let width = widgets::width(ui, "Редактор", 12.) + 14.;
        let r = self.click(c.area(346. - width, top - 2., width, 24.), "expand");
        let ink = widgets::plate(ui, &r, 4. * z, false);
        icon::paint(
            ui,
            Icon::Pencil,
            MUTED,
            c.pt(359. - width, top + 10.),
            12. * z,
        );
        self.label(370. - width, top + 10., "Редактор", 12., ink);
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), "Редактор текста")
        });
        if r.on_hover_text("Открыть редактор текста").clicked() {
            self.actions.push(Change::Edit(n.id));
        }
        let mut value = n.text.clone();
        let field = widgets::field(
            &mut *self.ui,
            self.id.with("text"),
            c.area(14., top + 28., 332., 116.),
            &mut value,
            if line {
                "Введите реплику…"
            } else {
                "Чем закончится разговор?"
            },
            z,
            true,
        );
        if field.gained_focus() {
            *self.selected = n.id;
        }
        if field.changed() && value != n.text {
            self.actions.push(Change::Text(n.id, value));
        }
        if line {
            let count = n.answers().len();
            let section = if count == 0 {
                "Ответы и переходы".into()
            } else {
                format!("Ответы  ·  {count}")
            };
            self.label(14., 277., &section, 12., MUTED);
        }
    }
    fn jump(&mut self, n: &DialogueNode) {
        let (ui, c, z) = (&*self.ui, self.card, self.card.z);
        let path = n.dialogue.as_deref();
        self.label(14., 64., "Диалог для перехода", 12., MUTED);
        let area = c.area(14., 77., if path.is_some() { 288. } else { 332. }, 36.);
        let r = self.click(area, "target");
        ui.painter().rect(
            area,
            7. * z,
            CHROME,
            Stroke::new(z, EDGE),
            StrokeKind::Inside,
        );
        widgets::plate(ui, &r, 7. * z, false);
        let name = path
            .and_then(|p| Path::new(p).file_stem()?.to_str())
            .unwrap_or("Выбрать диалог…");
        icon::paint(
            ui,
            Icon::Message,
            color(n.kind),
            area.left_center() + vec2(18., 0.) * z,
            16. * z,
        );
        widgets::clipped(ui, area.shrink2(vec2(34., 0.) * z), name, 14. * z, TEXT);
        icon::paint(
            ui,
            Icon::Down,
            MUTED,
            area.right_center() - vec2(17., 0.) * z,
            14. * z,
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), name));
        picker::anchor(ui, n.id, area);
        if r.on_hover_text(path.unwrap_or("Выберите файл диалога"))
            .clicked()
        {
            self.actions.push(Change::Menu(Popup::Dialogue(n.id)));
        }
        if let Some(path) = path {
            let open = self.click(c.area(310., 77., 36., 36.), "open");
            widgets::glyph(ui, &open, Icon::OpenInTab, "Открыть диалог", false, z);
            if open.on_hover_text("Открыть диалог").clicked() {
                self.actions.push(Change::Open(path.into()));
            }
        }
        self.label(14., 133., "Если переход недоступен", 12., MUTED);
    }
    // At overview scale, retain the same geometry and sockets but replace
    // miniature inputs with a readable summary. A double click restores editing.
    fn overview(&mut self, d: &Dialogue, n: &DialogueNode, body: Response, map: bool) {
        let c = self.card;
        let ui = &*self.ui;
        let kind = match n.kind {
            NodeKind::Start => "Начало",
            NodeKind::Line => "Реплика",
            NodeKind::Jump => "Переход",
            NodeKind::End => "Конец",
        };
        let title = if n.kind == NodeKind::Start {
            kind.into()
        } else {
            format!("{kind} #{}", n.id)
        };
        let body_text = if map && !body.hovered() {
            String::new()
        } else {
            excerpt(n, 320)
        };
        let summary = match n.kind {
            NodeKind::Start => d.title.as_str(),
            NodeKind::Jump => n.dialogue.as_deref().unwrap_or("Выбрать диалог"),
            NodeKind::Line if n.text.trim().is_empty() => "Нет текста",
            NodeKind::End if n.text.trim().is_empty() => "Конец разговора",
            _ => body_text.as_str(),
        };
        if !map {
            Self::summary(ui, c, self.assets, n, &title, summary);
        }
        body.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, body.enabled(), &title)
        });
        if body.drag_started() {
            *self.selected = n.id;
        }
        if body.dragged_by(PointerButton::Primary) {
            self.actions.push(Change::Move(
                n.id,
                body.drag_delta() / c.z,
                body.drag_started(),
            ));
        }
        if body.double_clicked() || body.clicked() && theme::keyboard_focused(ui, &body) {
            self.actions.push(Change::Focus(n.id));
        }
        body.on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_ui(|ui| {
                ui.set_max_width(340.);
                ui.colored_label(FOCUS, title);
                ui.label(summary.chars().take(320).collect::<String>());
                ui.colored_label(MUTED, "Двойной щелчок — перейти к редактированию");
            });
    }

    fn summary(
        ui: &Ui,
        c: &Card,
        assets: &mut Assets,
        n: &DialogueNode,
        title: &str,
        summary: &str,
    ) {
        let color = color(n.kind);
        let font = (22. * c.z).clamp(10.5, 13.);
        let head = c
            .rect
            .shrink2(vec2(8., 0.))
            .with_max_y(c.rect.top() + (45. * c.z).max(21.));
        icon::paint(
            ui,
            symbol(n.kind),
            color,
            head.left_center() + vec2(6., 0.),
            font + 2.,
        );
        let mut text = head.with_min_x(head.left() + 17.);
        if !n.condition.is_empty() {
            let (symbol, tint) = condition::style(&n.condition, assets.catalog);
            icon::paint(
                ui,
                symbol,
                tint,
                head.right_center() - vec2(5., 0.),
                font + 2.,
            );
            text.max.x -= 16.;
        }
        widgets::clipped_font(ui, text, title, widgets::strong(font), color);
        let mut area = c.rect.shrink2(vec2(10., 5.)).with_min_y(head.bottom() + 4.);
        if n.kind == NodeKind::Jump {
            area.max.y = c.pt(0., 107.).y;
        }
        if n.kind == NodeKind::Start && n.choices.len() > 1 {
            area.max.y = c.pt(0., 155.).y;
        }
        if n.kind == NodeKind::Line {
            area.max.y = c.pt(0., if n.has_otherwise() { 243. } else { 291. }).y;
            if let Some(speaker) = n.speaker.as_deref().and_then(|p| assets.character(p)) {
                widgets::clipped_font(
                    ui,
                    area.with_max_y(area.top() + 16.),
                    &speaker.name,
                    widgets::strong(font),
                    TEXT,
                );
                area.min.y += 18.;
            }
        }
        let mut job = egui::text::LayoutJob::simple(
            summary.chars().take(180).collect(),
            egui::FontId::proportional(font),
            TEXT,
            area.width(),
        );
        job.wrap.max_rows = (area.height() / (font * 1.25)).floor().max(1.) as usize;
        job.wrap.break_anywhere = false;
        ui.painter_at(area)
            .galley(area.min, ui.painter().layout_job(job), TEXT);
        for i in ports(n) {
            let y = c.output_y(n, i);
            let (label, ink) = if i == OTHERWISE {
                ("Иначе", AMBER)
            } else if n.kind == NodeKind::Line && !n.has_direct_output()
                || n.kind == NodeKind::Start && i > 0
            {
                let Some(answer) = n.choices.get(i) else {
                    continue;
                };
                (
                    answer.text.as_str(),
                    if answer.condition.is_empty() {
                        MUTED
                    } else {
                        FOCUS
                    },
                )
            } else {
                continue;
            };
            let row = c.area(2., y - 26., 356., 52.);
            if ui.is_rect_visible(row) {
                ui.painter()
                    .hline(row.x_range(), row.top(), Stroke::new(1.0_f32, EDGE));
                widgets::clipped(ui, row.shrink2(vec2(9., 0.)), label, font, ink);
            }
        }
    }

    pub fn draw(&mut self, d: &Dialogue, n: &DialogueNode, zoom: f32, traced: bool) {
        let (ui, c, z) = (&*self.ui, self.card, self.card.z);
        let overview = zoom < OVERVIEW_ZOOM;
        let body = ui.interact(
            c.rect,
            self.id,
            if overview {
                Sense::click_and_drag()
            } else {
                Sense::click()
            },
        );
        if body.clicked() {
            *self.selected = n.id;
        }
        if let Some(path) = body.dnd_release_payload::<PathBuf>()
            && files::is_character(&path)
            && matches!(n.kind, NodeKind::Line | NodeKind::End)
        {
            self.actions
                .push(Change::Speaker(n.id, Some(portable(&path))));
        }
        body.context_menu(|ui| {
            if n.kind == NodeKind::Line && widgets::action(ui, "+ Вариант ответа", false).clicked()
            {
                self.actions.push(Change::Answer(n.id));
                ui.close();
            }
            if n.kind != NodeKind::Start && widgets::action(ui, "Удалить ноду", false).clicked()
            {
                self.actions.push(Change::Delete(n.id));
                ui.close();
            }
        });
        let selected = *self.selected == n.id;
        let tint = color(n.kind);
        if zoom < MAP_ZOOM {
            let active = selected || body.hovered() || theme::keyboard_focused(ui, &body);
            let ink = if active {
                tint
            } else {
                widgets::accent(tint, 0.5)
            };
            let fill = widgets::accent(tint, if active { 0.22 } else { 0.065 });
            ui.painter().rect(
                c.rect,
                (25. * z).min(6.),
                fill,
                Stroke::new(if active { 2.0_f32 } else { 1. }, ink),
                StrokeKind::Inside,
            );
            if c.rect.width() > 38. && c.rect.height() > 18. {
                let center = c.rect.center();
                if c.rect.width() > 55. {
                    icon::paint(ui, symbol(n.kind), tint, center - vec2(14., 0.), 13.);
                }
                let at = center + vec2(if c.rect.width() > 55. { 7. } else { 0. }, 0.);
                ui.painter_at(c.rect).text(
                    at,
                    Align2::CENTER_CENTER,
                    format!("#{}", n.id),
                    widgets::strong(11.),
                    TEXT,
                );
            }
            self.overview(d, n, body, true);
            return;
        }
        widgets::gradient(ui, c.rect, 12. * z, theme::PANEL_STOPS);
        let accent = if traced {
            OK
        } else if selected {
            tint
        } else {
            widgets::accent(tint, 0.19)
        };
        let radius = (11. * z).round().max(5.) as u8;
        let head_height = if overview {
            (45. * z).max(21.) / z
        } else {
            45.
        };
        let corners = egui::CornerRadius {
            nw: radius,
            ne: radius,
            ..Default::default()
        };
        ui.painter().rect_filled(
            c.area(1., 1., 358., head_height - 1.),
            corners,
            tint.gamma_multiply(if selected { 0.12 } else { 0.065 }),
        );
        ui.painter().hline(
            c.area(2., 0., 356., 0.).x_range(),
            c.pt(0., head_height).y,
            Stroke::new(z, tint.gamma_multiply(0.16)),
        );
        ui.painter().rect_stroke(
            c.rect,
            12. * z,
            Stroke::new(
                if selected || traced {
                    (2. * z).max(1.6)
                } else {
                    (1.25 * z).max(1.)
                },
                accent,
            ),
            StrokeKind::Inside,
        );
        if overview {
            self.overview(d, n, body, false);
            return;
        }
        self.header(n);
        match n.kind {
            NodeKind::Start => self.start(d, n),
            NodeKind::Line => {
                self.speaker(n);
                self.text(n);
                self.answers(n);
            }
            NodeKind::End => self.text(n),
            NodeKind::Jump => self.jump(n),
        }
        if n.has_otherwise() {
            widgets::label(
                self.ui,
                c.pt(342., c.output_y(n, OTHERWISE)),
                Align2::RIGHT_CENTER,
                "Иначе",
                11. * z,
                AMBER,
            );
        }
    }

    fn answers(&mut self, n: &DialogueNode) {
        let (ui, c, z) = (&mut *self.ui, self.card, self.card.z);
        let lift = self.drag.filter(|d| d.node == n.id).map(|d| d.token);
        let rows = c
            .rows
            .iter()
            .filter(|r| Some(r.token) != lift)
            .chain(c.rows.iter().filter(|r| Some(r.token) == lift));
        for row in rows {
            if row.amount < 0.005 {
                continue;
            }
            let area = c.area(2., row.y - 28. * row.amount, 356., 56. * row.amount);
            if !ui.is_rect_visible(area) {
                continue;
            }
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt((self.id, row.token))
                    .max_rect(area),
            );
            child.set_clip_rect(area.intersect(ui.clip_rect()));
            let y = row.y;
            let offset = (1. - row.amount) * if row.index.is_some() { 7. } else { -5. };
            let at = |x: f32, w: f32, h: f32| c.area(x + offset, y - h * 0.5, w, h);
            child
                .painter()
                .hline(area.x_range(), area.top() + z, Stroke::new(z, EDGE));
            if let Some(i) = row.index {
                let key = self.id.with(("reply", row.token));
                let grip =
                    child.interact(at(12., 22., 32.), key.with("grip"), Sense::click_and_drag());
                grip.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        grip.enabled(),
                        "Изменить порядок ответов",
                    )
                });
                if n.answers().len() > 1 {
                    crate::components::menu::popup(&grip).show(|ui| {
                        for (to, label) in [
                            (i.checked_sub(1), "Переместить выше"),
                            (
                                (i + 1 < n.answers().len()).then_some(i + 1),
                                "Переместить ниже",
                            ),
                        ] {
                            if let Some(to) = to
                                && widgets::action(ui, label, false).clicked()
                            {
                                self.actions.push(Change::Reorder(n.id, i, to));
                                ui.close();
                            }
                        }
                    });
                }
                if grip.drag_started_by(PointerButton::Primary) {
                    let grab = child
                        .input(|i| i.pointer.press_origin())
                        .map_or(0., |p| (p.y - grip.rect.center().y) / z);
                    *self.drag = Some(motion::Drag {
                        node: n.id,
                        from: i,
                        to: i,
                        token: row.token,
                        grab,
                        indicator: row.y - 28.,
                    });
                    *self.selected = n.id;
                }
                let dragging = lift == Some(row.token);
                if dragging {
                    child.painter().rect_filled(area, 0., PANEL);
                    child.painter().rect(
                        grip.rect,
                        3. * z,
                        theme::ACTIVE,
                        Stroke::new(z, FOCUS),
                        StrokeKind::Inside,
                    );
                } else if grip.hovered() || theme::keyboard_focused(&child, &grip) {
                    child.painter().rect_filled(grip.rect, 3. * z, theme::HOVER);
                }
                let ink = if dragging || grip.hovered() {
                    FOCUS
                } else {
                    MUTED
                };
                for dx in [-2.5, 2.5] {
                    for dy in [-5., 0., 5.] {
                        child
                            .painter()
                            .circle_filled(c.pt(23. + offset + dx, y + dy), z, ink);
                    }
                }
                grip.on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text("Нажмите или перетащите для смены порядка · Esc — отменить");
                widgets::label(
                    &child,
                    c.pt(38. + offset, y),
                    Align2::LEFT_CENTER,
                    format!("{:02}", i + 1),
                    10. * z,
                    MUTED,
                );
                let mut value = row.choice.text.clone();
                let input = widgets::field(
                    &mut child,
                    key.with("text"),
                    at(56., 213., 36.),
                    &mut value,
                    "Текст ответа",
                    z,
                    false,
                );
                if input.gained_focus() {
                    *self.selected = n.id;
                }
                if input.changed() && value != row.choice.text {
                    self.actions.push(Change::Choice(n.id, i, value));
                }
                let rule =
                    child.interact(at(275., 30., 29.), key.with("condition"), Sense::click());
                variables::anchor(&child, n.id, Some(i), rule.rect);
                let condition = &row.choice.condition;
                let (symbol, tint) = condition::style(condition, self.assets.catalog);
                if !condition.is_empty() {
                    child
                        .painter()
                        .rect_filled(rule.rect, 6. * z, tint.gamma_multiply(0.12));
                }
                widgets::plate(&child, &rule, 6. * z, false);
                icon::paint(&child, symbol, tint, rule.rect.center(), 16. * z);
                rule.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        rule.enabled(),
                        "Условие ответа",
                    )
                });
                if condition::tooltip(rule, &row.choice.condition, self.assets.catalog).clicked() {
                    self.actions
                        .push(Change::Menu(Popup::Condition(n.id, Some(i))));
                }
                let close = child.interact(at(311., 30., 29.), key.with("delete"), Sense::click());
                widgets::glyph(&child, &close, Icon::Close, "Удалить ответ", false, z);
                if close.on_hover_text("Удалить ответ").clicked() {
                    self.actions.push(Change::Remove(n.id, i));
                }
                if dragging {
                    child
                        .painter()
                        .rect_filled(area, 0., FOCUS.gamma_multiply(0.16));
                }
            } else {
                child
                    .painter()
                    .rect_filled(at(56., 213., 36.), 7. * z, WELL);
                widgets::clipped(&child, at(66., 193., 36.), &row.choice.text, 14. * z, MUTED);
                icon::paint(&child, Icon::Close, MUTED, c.pt(326. + offset, y), 16. * z);
                child
                    .painter()
                    .rect_filled(area, 0., PANEL.gamma_multiply(1. - row.amount));
            }
        }
        if let Some(drag) = self.drag.filter(|d| d.node == n.id) {
            let bar = c.area(10., drag.indicator, 340., 1.5);
            ui.painter().rect_filled(bar, 0., FOCUS);
        }
        let direct = n.has_direct_output();
        let r = ui.interact(
            c.area(
                14.,
                c.world.height() - 46.,
                if direct { 174. } else { 332. },
                34.,
            ),
            self.id.with("answer"),
            Sense::click(),
        );
        ui.painter().rect(
            r.rect,
            7. * z,
            CHROME,
            Stroke::new(z, EDGE),
            StrokeKind::Inside,
        );
        widgets::plate(ui, &r, 7. * z, false);
        r.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                r.enabled(),
                "Добавить вариант ответа",
            )
        });
        widgets::label(
            ui,
            r.rect.center(),
            Align2::CENTER_CENTER,
            "+ Вариант ответа",
            13. * z,
            FOCUS,
        );
        if r.clicked() {
            self.actions.push(Change::Answer(n.id));
        }
        if direct {
            self.route(n, 0, c.area(198., c.world.height() - 46., 148., 34.));
        }
    }
}

fn title_error(title: &str) -> bool {
    title.trim().is_empty() || title.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
}
