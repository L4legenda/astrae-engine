use super::*;
use astrae_paint::{brushes, paint::BrushSettings};

pub(super) struct Tools {
    pub tool: Tool,
    pub colors: [[f32; 4]; 2],
    pub capture: bool,
    pub opacity: f32,
    pub radial: bool,
    pub reverse: bool,
    pub transparent: bool,
    pub combine: usize,
    pub tolerance: i32,
    pub contiguous: bool,
    pub sample_all: bool,
    pub quick: i32,
    pub adjusting: Option<(Pos2, f32)>,
    sizes: [f32; 4],
    hardness: f32,
    drawing: Tool,
    selection: Select,
    pixel_erase: bool,
    square: [bool; 2],
    preset: Option<usize>,
    category: usize,
    presets: HashMap<usize, f32>,
    samples: HashMap<usize, egui::TextureHandle>,
    picker: Option<palette::Picker>,
    slider_offset: Option<f32>,
    recent: Vec<[f32; 4]>,
}
const INITIAL: [[f32; 4]; 2] = [[0., 0., 0., 1.], [1.; 4]];
const SELECT: [(Select, &str, &str); 9] = [
    (Select::Rectangle, "Прямоугольник", "M"),
    (Select::Ellipse, "Эллипс", "Shift+M"),
    (Select::Lasso, "Лассо", "L"),
    (Select::Polygon, "Многоугольное лассо", "Shift+L"),
    (Select::Wand, "Волшебная палочка", "W"),
    (Select::Quick, "Быстрое выделение", "Shift+W"),
    (Select::Object, "Выделение объекта", ""),
    (Select::Row, "Строка", ""),
    (Select::Column, "Столбец", ""),
];

fn selection_glyph(tool: Select) -> Icon {
    match tool {
        Select::Ellipse => Icon::SelectionEllipse,
        Select::Lasso => Icon::Lasso,
        Select::Polygon => Icon::Polygon,
        Select::Wand | Select::Object => Icon::Wand,
        Select::Quick => Icon::Brush,
        _ => Icon::Marquee,
    }
}

/// Flat command buttons use the same animated hover material as the rail.
pub(super) fn option(ui: &mut Ui, text: &str, active: bool) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(13.), TEXT);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 20., 28.), Sense::click());
    if ui.is_rect_visible(rect) {
        if active {
            ui.painter().rect_filled(rect, 6., ACTIVE);
        }
        if response.hovered() || response.is_pointer_button_down_on() {
            paint_button_fx(ui, &response, 0.75, 6.);
        }
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, TEXT);
    }
    response
}

pub(super) fn samples() -> Vec<[f32; 4]> {
    vec![
        INITIAL[0],
        INITIAL[1],
        [0.94, 0.25, 0.27, 1.],
        [1., 0.68, 0.22, 1.],
        [0.31, 0.74, 0.64, 1.],
        [0.27, 0.55, 0.95, 1.],
        [0.6, 0.41, 0.9, 1.],
        [1., 0.52, 0.33, 1.],
    ]
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            tool: Tool::Brush,
            drawing: Tool::Brush,
            colors: INITIAL,
            capture: false,
            opacity: 1.,
            hardness: 0.86,
            sizes: [24., 1., 24., 1.],
            selection: Select::Rectangle,
            pixel_erase: false,
            square: [false; 2],
            radial: false,
            reverse: false,
            transparent: false,
            combine: 0,
            tolerance: 32,
            contiguous: true,
            sample_all: false,
            quick: 30,
            adjusting: None,
            preset: None,
            category: 0,
            presets: Default::default(),
            samples: Default::default(),
            picker: None,
            slider_offset: None,
            recent: samples(),
        }
    }
}

impl Tools {
    pub fn modal(&self) -> bool {
        self.picker.is_some()
    }
    pub fn sizeable(&self) -> bool {
        matches!(self.tool, Tool::Brush | Tool::Pencil | Tool::Eraser)
    }
    pub fn pixel(&self) -> bool {
        self.tool == Tool::Pencil || self.tool == Tool::Eraser && self.pixel_erase
    }
    pub fn square(&self) -> bool {
        self.square[usize::from(self.tool == Tool::Eraser)]
    }
    fn index(&self) -> usize {
        match self.tool {
            Tool::Pencil => 1,
            Tool::Eraser => 2 + usize::from(self.pixel_erase),
            _ => 0,
        }
    }
    pub fn size(&self) -> f32 {
        self.sizes[self.index()]
    }
    pub fn set_size(&mut self, size: f32) {
        let size = size.clamp(1., 256.);
        let idx = self.index();
        self.sizes[idx] = if self.pixel() { size.round() } else { size };
        if idx == 0
            && let Some(id) = self.preset
        {
            self.presets.insert(id, size);
        }
    }
    pub fn end_size(&mut self) {
        self.capture = false;
        self.adjusting = None;
        self.slider_offset = None;
    }
    pub fn brush(&self, pen: bool) -> BrushSettings {
        let mut brush = BrushSettings {
            size: self.size(),
            hardness: if self.pixel() { 1. } else { self.hardness },
            opacity: self.opacity,
            color: self.colors[0],
            background: self.colors[1],
            erase: self.tool == Tool::Eraser,
            aliased: self.pixel(),
            pressure_size: pen && !self.pixel(),
            square: self.pixel() && self.square(),
            ..Default::default()
        };
        if self.tool == Tool::Brush
            && let Some(index) = self.preset
        {
            brushes::library().presets[index].apply(&mut brush);
        }
        brush
    }
    pub fn gradient(&self) -> [[f32; 4]; 2] {
        let mut colors = self.colors;
        if self.transparent {
            colors[1] = colors[0];
            colors[1][3] = 0.;
        }
        if self.reverse {
            colors.swap(0, 1);
        }
        colors
    }
    pub fn choose(&mut self, tool: Tool) {
        self.tool = tool;
        if let Tool::Select(kind) = tool {
            self.selection = kind;
        }
        if matches!(tool, Tool::Brush | Tool::Pencil) {
            self.drawing = tool;
        }
        self.end_size();
    }
    pub fn keys(
        &mut self,
        ui: &Ui,
        doc: &mut PhotoDocument,
        transform: &mut transform::Transform,
        notice: &mut Option<String>,
    ) {
        let mods = ui.input(|i| i.modifiers);
        let press = |key| ui.input(|i| i.key_pressed(key));
        if mods.command || mods.ctrl {
            if press(Key::Z) || press(Key::Y) {
                if transform.active() {
                    transform.cancel(doc);
                }
                if press(Key::Y) || mods.shift {
                    doc.redo()
                } else {
                    doc.undo()
                }
            } else if press(Key::T) {
                self.choose(Tool::Transform);
                transform.start(doc, notice);
            } else {
                for (key, command) in [
                    (Key::A, "select.all"),
                    (Key::D, "select.deselect"),
                    (Key::I, "select.inverse"),
                ] {
                    if press(key) {
                        *notice = doc.layer_command(command, json!({})).err();
                    }
                }
            }
            return;
        }
        if press(Key::Escape) && transform.active() {
            transform.cancel(doc);
            self.choose(Tool::Move);
            return;
        }
        if press(Key::Enter) && transform.active() {
            transform.apply(doc, notice);
            return;
        }
        let toggle = |first, second| if mods.shift { second } else { first };
        for (key, tool) in [
            (
                Key::B,
                if mods.shift {
                    if self.drawing == Tool::Pencil {
                        Tool::Brush
                    } else {
                        Tool::Pencil
                    }
                } else {
                    self.drawing
                },
            ),
            (Key::E, Tool::Eraser),
            (Key::G, Tool::Fill),
            (Key::U, Tool::Gradient),
            (Key::I, Tool::Eyedropper),
            (Key::V, Tool::Move),
            (Key::H, Tool::Hand),
            (
                Key::M,
                Tool::Select(toggle(Select::Rectangle, Select::Ellipse)),
            ),
            (Key::L, Tool::Select(toggle(Select::Lasso, Select::Polygon))),
            (Key::W, Tool::Select(toggle(Select::Wand, Select::Quick))),
        ] {
            if press(key) {
                if transform.active() {
                    transform.apply(doc, notice);
                }
                self.choose(tool);
                break;
            }
        }
        if press(Key::X) {
            self.colors.swap(0, 1);
        }
        if press(Key::D) {
            self.colors = INITIAL;
        }
        if press(Key::OpenBracket) {
            self.set_size(self.size() - 1.);
        }
        if press(Key::CloseBracket) {
            self.set_size(self.size() + 1.);
        }
    }

    pub fn swatches(
        &mut self,
        ui: &mut Ui,
        rail: Rect,
        doc: &mut PhotoDocument,
        mut drop: Option<&mut gesture::ColorDrop>,
    ) {
        let defaults = Rect::from_min_size(rail.left_bottom() + vec2(8., -65.), vec2(17., 17.));
        let reset = ui.interact(defaults, ui.scope_id().with("reset-color"), Sense::click());
        for i in [1, 0] {
            ui.painter().rect(
                Rect::from_min_size(
                    defaults.min + Vec2::splat(1. + i as f32 * 5.),
                    Vec2::splat(8.),
                ),
                1.,
                palette::color(INITIAL[i]),
                Stroke::new(1.0_f32, EDGE),
                StrokeKind::Inside,
            );
        }
        if reset.on_hover_text("Чёрный и белый · D").clicked() {
            self.colors = INITIAL;
        }
        if glyph(
            ui,
            defaults.translate(vec2(21., 0.)),
            "swap-color",
            Icon::Refresh,
            "Поменять цвета · X",
            false,
        )
        .clicked()
        {
            self.colors.swap(0, 1);
        }
        for i in [1, 0] {
            let rect = Rect::from_min_size(
                rail.left_bottom() + vec2(9., -46.) + Vec2::splat(i as f32 * 14.),
                Vec2::splat(22.),
            );
            let r = ui.interact(
                rect,
                ui.scope_id().with(("swatch", i)),
                Sense::click_and_drag(),
            );
            ui.painter().rect(
                rect,
                1.,
                palette::color(self.colors[i]),
                Stroke::new(1.0_f32, EDGE),
                StrokeKind::Inside,
            );
            let clicked = match drop.as_deref_mut() {
                Some(gesture) => gesture.swatch(&r, self.colors[i], doc),
                None => r.clicked() && ui.input(|i| i.focused),
            };
            if clicked {
                self.picker = Some(palette::Picker::new(i, self.colors[i]));
            }
            if !r.is_pointer_button_down_on() && !drop.as_ref().is_some_and(|d| d.active()) {
                let name = if i == 0 {
                    "Основной цвет"
                } else {
                    "Фоновый цвет"
                };
                r.on_hover_text(format!("{name}. Нажмите, чтобы выбрать цвет. Удерживайте и перетащите на изображение для заливки. Esc — отменить."));
            }
        }
        doc.set_tool_colors(self.colors[0], self.colors[1]);
    }

    pub fn toolbar(
        &mut self,
        ui: &mut Ui,
        rail: Rect,
        context: Rect,
        doc: &mut PhotoDocument,
        transform: &mut transform::Transform,
        notice: &mut Option<String>,
    ) {
        crate::theme::gradient(ui.painter(), rail, crate::theme::CHROME_STOPS);
        ui.painter()
            .vline(rail.right(), rail.y_range(), Stroke::new(1.0_f32, EDGE));
        let side = if rail.height() < 416. { 28. } else { 34. };
        let gap = if side < 32. { 3. } else { 8. };
        let slot = |i: usize| {
            Rect::from_center_size(
                pos2(
                    rail.center().x,
                    rail.top() + 8. + side / 2. + i as f32 * (side + gap),
                ),
                Vec2::splat(side),
            )
        };
        let mut chosen = None;
        for (i, (tool, value, hint)) in [
            (Tool::Move, Icon::Move, "Перемещение · V / Рука · H"),
            (
                Tool::Select(self.selection),
                selection_glyph(self.selection),
                "Выделение · M · ПКМ — инструменты",
            ),
            (
                Tool::Transform,
                Icon::Scale,
                "Свободная трансформация · Ctrl+T",
            ),
            (
                self.drawing,
                if self.drawing == Tool::Pencil {
                    Icon::Pencil
                } else {
                    Icon::Brush
                },
                "Кисть / Карандаш · B / Shift+B",
            ),
            (Tool::Eraser, Icon::Erase, "Ластик · E · ПКМ — режимы"),
            (
                Tool::Gradient,
                Icon::Gradient,
                "Градиент · U / Заливка · G / Пипетка · I",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let current = match (i, self.tool) {
                (0, Tool::Hand) => Tool::Hand,
                (5, Tool::Fill | Tool::Eyedropper) => self.tool,
                _ => tool,
            };
            let rect = slot(i);
            let response = glyph(
                ui,
                rect,
                hint,
                match current {
                    Tool::Hand => Icon::Hand,
                    Tool::Fill => Icon::Bucket,
                    Tool::Eyedropper => Icon::Pipette,
                    _ => value,
                },
                hint,
                self.tool == current,
            );
            if i == 1 || i >= 3 {
                let end = rect.right_bottom() - vec2(4., 4.);
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![end, end - vec2(5., 0.), end - vec2(0., 5.)],
                    MUTED,
                    Stroke::NONE,
                ));
            }
            if response.clicked() {
                chosen = Some(current);
            }
            menu::context(&response).show(|ui| {
                let mut item = |tool, icon, title: &str, key: &str| {
                    if menu::item(ui, icon, title, key) {
                        chosen = Some(tool);
                        ui.close();
                    }
                };
                match i {
                    0 => {
                        item(Tool::Move, Icon::Move, "Перемещение", "V");
                        item(Tool::Hand, Icon::Hand, "Рука", "H");
                    }
                    1 => {
                        for (kind, title, key) in SELECT {
                            item(Tool::Select(kind), selection_glyph(kind), title, key);
                        }
                    }
                    2 => item(
                        Tool::Transform,
                        Icon::Scale,
                        "Свободная трансформация",
                        "Ctrl+T",
                    ),
                    3 => {
                        item(Tool::Brush, Icon::Brush, "Кисть", "B");
                        item(Tool::Pencil, Icon::Pencil, "Карандаш", "Shift+B");
                    }
                    4 => {
                        for (pixel, name) in [(false, "Ластик"), (true, "Пиксельный ластик")]
                        {
                            if menu::item(ui, Icon::Erase, name, "E") {
                                self.pixel_erase = pixel;
                                chosen = Some(Tool::Eraser);
                                ui.close();
                            }
                        }
                    }
                    _ => {
                        item(Tool::Fill, Icon::Bucket, "Заливка", "G");
                        item(Tool::Gradient, Icon::Gradient, "Градиент", "U");
                        item(Tool::Eyedropper, Icon::Pipette, "Пипетка", "I");
                    }
                }
            });
        }
        if let Some(tool) = chosen {
            if transform.active() && tool != Tool::Transform {
                transform.apply(doc, notice);
            }
            self.choose(tool);
            if tool == Tool::Transform {
                transform.start(doc, notice);
            }
        }
        history_buttons(ui, rail, doc);
        if self.sizeable() {
            self.brush_button(ui, context);
        } else {
            row(ui, context, "image-options", |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(std::mem::discriminant(&self.tool))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .scroll_source(egui::scroll_area::ScrollSource::MOUSE_WHEEL)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        match self.tool {
                            Tool::Select(selection) => {
                                self.selection_options(ui, selection, doc, notice)
                            }
                            Tool::Transform => transform.toolbar(ui, doc, notice),
                            Tool::Gradient => {
                                if option(ui, "Линейный", !self.radial).clicked() {
                                    self.radial = false;
                                }
                                if option(ui, "Радиальный", self.radial).clicked() {
                                    self.radial = true;
                                }
                                if option(ui, "Инверсия", self.reverse).clicked() {
                                    self.reverse ^= true;
                                }
                                if option(ui, "К прозрачному", self.transparent).clicked()
                                {
                                    self.transparent ^= true;
                                }
                            }
                            _ => {
                                ui.label(match self.tool {
                                    Tool::Fill => "Заливка",
                                    Tool::Eyedropper => "Пипетка",
                                    Tool::Hand => "Рука",
                                    _ => "Перемещение",
                                });
                            }
                        }
                    });
            });
        }
    }

    fn selection_options(
        &mut self,
        ui: &mut Ui,
        selection: Select,
        doc: &mut PhotoDocument,
        notice: &mut Option<String>,
    ) {
        use crate::components::button::Button;
        for (mode, name) in ["Новое", "Добавить", "Вычесть", "Пересечь"]
            .iter()
            .enumerate()
        {
            if option(ui, name, self.combine == mode).clicked() {
                self.combine = mode;
            }
        }
        for (name, key, command) in [
            ("Всё", "Ctrl+A", "select.all"),
            ("Снять", "Ctrl+D", "select.deselect"),
            ("Инверсия", "Ctrl+I", "select.inverse"),
        ] {
            if option(ui, name, false).on_hover_text(key).clicked() {
                *notice = doc.layer_command(command, json!({})).err();
            }
        }
        let can_flip = doc.document.selection.is_some()
            && !doc.mask_target
            && doc.paintable()
            && doc.movable();
        for (icon, name, command) in [
            (
                Icon::FlipHorizontal,
                "Отразить по горизонтали",
                "edit.transform.flipHorizontal",
            ),
            (
                Icon::FlipVertical,
                "Отразить по вертикали",
                "edit.transform.flipVertical",
            ),
        ] {
            if ui
                .add_enabled(
                    can_flip,
                    Button::flat_icon(icon, name)
                        .size(Vec2::splat(28.))
                        .icon_size(16.),
                )
                .clicked()
            {
                *notice = doc.layer_command(command, json!({})).err();
            }
        }
        if matches!(selection, Select::Wand | Select::Quick | Select::Object)
            && option(ui, "Все слои", self.sample_all).clicked()
        {
            self.sample_all ^= true;
        }
        match selection {
            Select::Wand => {
                if option(ui, "Смежные", self.contiguous).clicked() {
                    self.contiguous ^= true;
                }
                if option(ui, "−", false).clicked() {
                    self.tolerance = (self.tolerance - 4).max(0);
                }
                ui.add(
                    egui::DragValue::new(&mut self.tolerance)
                        .range(0..=255)
                        .prefix("Допуск "),
                );
                if option(ui, "+", false).clicked() {
                    self.tolerance = (self.tolerance + 4).min(255);
                }
            }
            Select::Quick => {
                if option(ui, "Кисть −", false).clicked() {
                    self.quick = (self.quick - 5).max(1);
                }
                ui.add(
                    egui::DragValue::new(&mut self.quick)
                        .range(1..=256)
                        .suffix(" px"),
                );
                if option(ui, "Кисть +", false).clicked() {
                    self.quick = (self.quick + 5).min(256);
                }
            }
            _ => {}
        }
    }

    fn brush_button(&mut self, ui: &mut Ui, area: Rect) {
        let name = match self.tool {
            Tool::Pencil => "Карандаш",
            Tool::Eraser => {
                if self.pixel_erase {
                    "Пикс. ластик"
                } else {
                    "Ластик"
                }
            }
            _ => "Кисти",
        };
        let shape = match self.tool {
            Tool::Pencil => Icon::Pencil,
            Tool::Eraser => Icon::Erase,
            _ => Icon::Brush,
        };
        let rect = Rect::from_min_size(
            area.min,
            vec2(if self.pixel() { 154. } else { 128. }, area.height()),
        );
        let r = ui.interact(rect, ui.scope_id().with("presets"), Sense::click());
        let c = if r.hovered() { FOCUS } else { TEXT };
        icon::paint(ui, shape, c, rect.left_center() + vec2(14., 0.), 15.);
        label(
            ui.painter(),
            rect.left_center() + vec2(26., 0.),
            Align2::LEFT_CENTER,
            &format!("{name} · {:.0} px", self.size()),
            13.,
            c,
        );
        icon::paint(ui, Icon::Down, c, rect.right_center() - vec2(13., 0.), 12.);
        let library = self.tool == Tool::Brush;
        let width = if library {
            (ui.ctx().content_rect().width() - 165.).clamp(250., 460.)
        } else {
            264.
        };
        menu::popup(&r)
            .width(width)
            .gap(4.)
            .frame(
                crate::theme::chrome(PANEL)
                    .inner_margin(12.)
                    .corner_radius(8.),
            )
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(width - 26.);
                ui.spacing_mut().item_spacing = vec2(10., 10.);
                if library {
                    self.catalog(ui);
                    return;
                }
                let mut size = self.size();
                if ui
                    .add(
                        egui::Slider::new(&mut size, 1.0..=256.0)
                            .text("Размер")
                            .suffix(" px")
                            .max_decimals(1),
                    )
                    .changed()
                {
                    self.set_size(size);
                }
                ui.add(egui::Slider::new(&mut self.opacity, 0.01..=1.).text("Непрозрачность"));
                if self.pixel() {
                    let index = usize::from(self.tool == Tool::Eraser);
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.square[index], false, "Круг");
                        ui.selectable_value(&mut self.square[index], true, "Квадрат");
                    });
                } else {
                    ui.add(egui::Slider::new(&mut self.hardness, 0.0..=1.).text("Жёсткость"));
                }
            });
    }

    fn catalog(&mut self, ui: &mut Ui) {
        let library = brushes::library();
        let height = (ui.ctx().content_rect().height() - 115.).clamp(140., 560.) - 56.;
        let width = ui.available_width();
        let (header, _) = ui.allocate_exact_size(vec2(width, 20.), Sense::hover());
        label(
            ui.painter(),
            header.left_center(),
            Align2::LEFT_CENTER,
            "Библиотека кистей",
            15.,
            TEXT,
        );
        label(
            ui.painter(),
            header.right_center(),
            Align2::RIGHT_CENTER,
            &format!("{} кистей", library.presets.len()),
            11.,
            MUTED,
        );
        let vertical = egui::Layout::top_down(egui::Align::Min);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(width * 0.31, height), vertical, |ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .id_salt("brush-groups")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let item = |ui: &mut Ui, name: &str, on: bool| {
                            let (rect, r) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 30.),
                                Sense::click(),
                            );
                            ui.painter().rect_filled(
                                rect,
                                5.,
                                if on {
                                    ACTIVE
                                } else if r.hovered() {
                                    crate::theme::HOVER
                                } else {
                                    Color32::from_rgb(26, 27, 34)
                                },
                            );
                            if on {
                                ui.painter().rect_stroke(
                                    rect,
                                    5.,
                                    Stroke::new(1.0_f32, FOCUS),
                                    StrokeKind::Inside,
                                );
                            }
                            if r.hovered() || r.is_pointer_button_down_on() {
                                paint_button_fx(ui, &r, 0.75, 5.);
                            }
                            label(
                                &ui.painter_at(rect),
                                rect.center(),
                                Align2::CENTER_CENTER,
                                name,
                                12.,
                                TEXT,
                            );
                            r.clicked()
                        };
                        for (i, title) in library.categories.iter().enumerate() {
                            if item(ui, category_label(title), self.category == i) {
                                self.category = i;
                            }
                        }
                        if item(ui, "Круглая кисть", false) {
                            self.preset = None;
                            self.set_size(24.);
                            ui.close();
                        }
                    });
            });
            let Some(group) = library.groups.get(self.category) else {
                return;
            };
            ui.allocate_ui_with_layout(vec2(width * 0.69 - 10., height), vertical, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                egui::ScrollArea::vertical()
                    .id_salt(("brushes", self.category))
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show_rows(ui, 66., group.len(), |ui, rows| {
                        for i in rows {
                            let id = group[i];
                            let preset = &library.presets[id];
                            let (rect, r) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 66.),
                                Sense::click(),
                            );
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let active = self.preset == Some(id);
                            ui.painter().rect_filled(
                                rect,
                                4.,
                                if active {
                                    ACTIVE
                                } else if r.hovered() {
                                    CHROME
                                } else {
                                    WELL
                                },
                            );
                            label(
                                ui.painter(),
                                rect.min + vec2(8., 3.),
                                Align2::LEFT_TOP,
                                &preset.name,
                                12.,
                                if active { FOCUS } else { TEXT },
                            );
                            if !self.samples.contains_key(&id)
                                && let Some(rgba) = brushes::preview(id)
                            {
                                let tex = ui.ctx().load_texture(
                                    format!("brush-{id}"),
                                    egui::ColorImage::from_rgba_unmultiplied(
                                        [rgba.width() as usize, rgba.height() as usize],
                                        rgba.as_raw(),
                                    ),
                                    egui::TextureOptions::LINEAR,
                                );
                                self.samples.insert(id, tex);
                            }
                            if let Some(tex) = self.samples.get(&id) {
                                let pic = Rect::from_min_max(
                                    rect.min + vec2(8., 19.),
                                    rect.max - vec2(8., 3.),
                                );
                                ui.painter().image(
                                    tex.id(),
                                    pic,
                                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                    Color32::WHITE,
                                );
                            }
                            if r.clicked() {
                                self.preset = Some(id);
                                self.set_size(
                                    self.presets.get(&id).copied().unwrap_or(preset.diameter),
                                );
                                ui.close();
                            }
                        }
                    });
            });
        });
    }
    pub fn rail_rect(&self, canvas: Rect) -> Rect {
        Rect::from_center_size(
            pos2(canvas.left() + 31.4, canvas.center().y),
            vec2(46.8, (canvas.height() * 0.68).min(391.)),
        )
    }
    pub fn sliders(&mut self, ui: &mut Ui, canvas: Rect) {
        let rail = self.rail_rect(canvas);
        let p = ui.painter_at(canvas);
        photo::controls::brush(&p, rail, 0, 0.);
        let height = (rail.height() / 2. - 44.).max(12.);
        let mut capture = false;
        for (i, what) in ["Размер кисти", "Непрозрачность"].iter().enumerate()
        {
            let center = rail.center() + vec2(0., (i as f32 - 0.5) * rail.height() / 2.);
            let track = Rect::from_center_size(center, vec2(14., height));
            let r = ui.interact(
                track.expand2(vec2(12., 11.)),
                ui.scope_id().with(what),
                Sense::click_and_drag(),
            );
            if r.clicked() || r.drag_started() {
                r.request_focus();
            }
            if r.has_focus() {
                let change = ui.input(|i| {
                    let plus = i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::ArrowRight);
                    let minus = i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowLeft);
                    (i32::from(plus) - i32::from(minus)) as f32
                        * if i.modifiers.shift { 10. } else { 1. }
                });
                if change != 0. {
                    if i == 0 {
                        self.set_size(self.size() + change);
                    } else {
                        self.opacity = (self.opacity + 0.01 * change).clamp(0.01, 1.);
                    }
                }
            }
            let f = if i == 0 {
                self.size().log2() / 8.
            } else {
                (self.opacity - 0.01) / 0.99
            };
            let mut pos = track.bottom() - height * f.clamp(0., 1.);
            if r.is_pointer_button_down_on() || r.clicked() || r.drag_stopped() {
                capture = true;
                let origin = ui
                    .input(|v| v.pointer.press_origin())
                    .or(r.interact_pointer_pos());
                if let Some(at) = r
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|i| i.pointer.interact_pos()))
                {
                    let offset = *self.slider_offset.get_or_insert_with(|| {
                        let dy = origin.map_or(0., |o| o.y - pos);
                        if dy.abs() < 10. { dy } else { 0. }
                    });
                    pos = (at.y - offset).clamp(track.top(), track.bottom());
                    let t = (track.bottom() - pos) / height;
                    if i == 0 {
                        self.set_size(2_f32.powf(8. * t));
                    } else {
                        self.opacity = 0.01 + 0.99 * t;
                    }
                }
            }
            let active = r.hovered() || r.is_pointer_button_down_on();
            let emphasis = ui
                .ctx()
                .animate_bool_with_time(r.id.with("hover"), active, 0.12);
            let tip = pos2(center.x, pos);
            p.rect(
                track,
                7.,
                WELL,
                Stroke::new(1.0_f32, EDGE),
                StrokeKind::Inside,
            );
            photo::controls::brush(
                &p,
                Rect::from_min_max(
                    pos2(center.x - 4., pos),
                    pos2(center.x + 4., track.bottom()),
                ),
                2,
                emphasis,
            );
            photo::controls::brush(
                &p,
                Rect::from_center_size(tip, vec2(25. + emphasis * 4., 14. + emphasis * 2.)),
                1,
                emphasis,
            );
            if active {
                let readout = if i == 0 {
                    format!("{:.0} px", self.size())
                } else {
                    format!("{:.0} %", 100. * self.opacity)
                };
                let badge = Rect::from_center_size(tip + vec2(60., 0.), vec2(64., 26.));
                p.rect(
                    badge,
                    5.,
                    PANEL,
                    Stroke::new(1.0_f32, FOCUS),
                    StrokeKind::Inside,
                );
                label(
                    &p,
                    badge.center(),
                    Align2::CENTER_CENTER,
                    &readout,
                    13.,
                    TEXT,
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
        }
        self.capture = capture && ui.input(|i| i.pointer.primary_down());
        if !self.capture {
            self.slider_offset = None;
        }
    }

    pub fn dialogs(&mut self, ui: &Ui, _notice: &mut Option<String>) {
        if let Some(picker) = &mut self.picker
            && picker.show(ui.ctx(), &mut self.colors, &mut self.recent)
        {
            self.picker = None;
        }
    }
}

fn category_label(name: &str) -> &str {
    match name {
        "Grunge" => "Гранж",
        "Markers" => "Маркеры",
        "Oils" => "Масло",
        "Charcoals" => "Уголь",
        "Pastels" => "Пастель",
        "Street Art" => "Стрит-арт",
        "Gouache" => "Гуашь",
        "Pens" => "Ручки",
        "Creative" => "Эффекты",
        "Paints" => "Живопись",
        "Lettering" => "Леттеринг",
        "Watercolors" => "Акварель",
        "Digital" => "Цифровые",
        "Inks" => "Тушь",
        "Basics" => "Базовые",
        "Design" => "Дизайн",
        "Pencils" => "Карандаши",
        "Comics" => "Комиксы",
        _ => name,
    }
}

pub(super) fn history_buttons(ui: &mut Ui, rail: Rect, doc: &mut PhotoDocument) {
    let bottom = rail.bottom();
    if rail.height() > 332. {
        for (i, hint, value) in [
            (0, "Отменить · Ctrl+Z", Icon::Undo),
            (1, "Повторить · Ctrl+Shift+Z", Icon::Redo),
        ] {
            let rect = Rect::from_center_size(
                pos2(rail.center().x, bottom - 119. + i as f32 * 34.),
                vec2(30., 29.),
            );
            ui.add_enabled_ui(
                if i == 0 {
                    doc.can_undo()
                } else {
                    doc.can_redo()
                },
                |ui| {
                    if glyph(ui, rect, hint, value, hint, false).clicked() {
                        if i == 0 { doc.undo() } else { doc.redo() }
                    }
                },
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixel_eraser_remembers_its_own_size() {
        let mut tools = Tools::default();
        tools.set_size(31.25);
        tools.choose(Tool::Eraser);
        tools.pixel_erase = true;
        tools.set_size(3.6);
        assert!(tools.brush(false).erase);
        assert_eq!(tools.size(), 4.);
        tools.pixel_erase = false;
        assert_eq!(tools.size(), 24.);
        tools.choose(Tool::Brush);
        assert_eq!(tools.size(), 31.25);
    }
}
