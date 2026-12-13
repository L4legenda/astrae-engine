//! Visual tokens and shared controls from the Bevy Editor theme.
use crate::effects::paint_button_fx;
use egui::{Color32, Frame, Rect, Stroke, StrokeKind, Ui, Vec2};

pub const TOP: f32 = 94.;
pub const SIDE: f32 = 316.;
pub const FOOT: f32 = 34.;
pub const TREE_HEADER: f32 = 37.;
pub const TREE_GRIP: f32 = 6.;
pub const DRAWER_MIN: f32 = 220.;
pub const DRAWER_RATIO: f32 = 0.46;
pub const DRAWER_TIME: f32 = 0.24;
pub const DRAWER_GRIP: f32 = 6.;
pub const GOLD: Color32 = Color32::from_rgb(193, 149, 92);
pub const FOLDER: Color32 = Color32::from_rgb(212, 166, 92);
pub const TEXT: Color32 = Color32::from_rgb(241, 238, 230);
pub const MUTED: Color32 = Color32::from_rgb(166, 168, 181);
pub const DISABLED_TEXT: Color32 = Color32::from_rgb(122, 128, 140);
pub const EDGE: Color32 = Color32::from_rgb(50, 49, 56);
pub const PANEL: Color32 = Color32::from_rgb(12, 14, 17);
pub const CHROME: Color32 = Color32::from_rgb(20, 21, 26);
pub const WELL: Color32 = Color32::from_rgb(8, 10, 13);
pub const HOVER: Color32 = Color32::from_rgb(41, 39, 48);
pub const ACTIVE: Color32 = Color32::from_rgb(57, 47, 34);
pub const FOCUS: Color32 = Color32::from_rgb(232, 195, 137);
pub const OK: Color32 = Color32::from_rgb(121, 205, 172);
pub const BLUE: Color32 = Color32::from_rgb(130, 186, 255);
pub const AMBER: Color32 = Color32::from_rgb(255, 198, 110);
pub const ERROR: Color32 = Color32::from_rgb(255, 102, 102);
pub const VIEW_AXES: [Color32; 3] = [
    Color32::from_rgb(255, 76, 80),
    Color32::from_rgb(81, 218, 117),
    Color32::from_rgb(83, 154, 248),
];
pub const CHROME_STOPS: [Color32; 3] = [
    Color32::from_rgb(32, 28, 28),
    CHROME,
    Color32::from_rgb(23, 22, 33),
];
pub const PANEL_STOPS: [Color32; 3] = [
    Color32::from_rgb(21, 20, 27),
    PANEL,
    Color32::from_rgb(9, 11, 14),
];
pub const WELL_STOPS: [Color32; 3] = [Color32::from_rgb(15, 15, 19), WELL, WELL];
pub const CARD: f32 = 180.;
pub const CARD_HEIGHT: f32 = 177.25;
pub const CARD_GAP: f32 = 10.;
pub const CARD_PREVIEW: f32 = 111.25;
pub const BROWSER_TOOLBAR: f32 = 44.;
pub const BROWSER_SIDEBAR: f32 = 224.;
pub const BROWSER_FILTER: f32 = 47.;
pub const BROWSER_STATUS: f32 = 28.;

pub fn gradient(painter: &egui::Painter, rect: Rect, colors: [Color32; 3]) {
    if !rect.is_positive() {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for (corner, color) in [
        (rect.left_top(), colors[0]),
        (rect.right_top(), colors[1]),
        (rect.right_bottom(), colors[2]),
        (rect.left_bottom(), colors[1]),
    ] {
        mesh.colored_vertex(corner, color);
    }
    mesh.indices.extend([0, 1, 3, 1, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

pub fn active_gradient_texture(ctx: &egui::Context) -> egui::TextureHandle {
    const SIZE: usize = 32;
    let middle = Color32::from_rgb(32, 30, 35);
    let colors = [ACTIVE, middle, PANEL].map(egui::Rgba::from);
    let pixels = (0..SIZE * SIZE)
        .map(|index| {
            let t = ((index % SIZE) + (index / SIZE)) as f32 / (SIZE - 1) as f32;
            Color32::from(if t < 1. {
                egui::lerp(colors[0]..=colors[1], t)
            } else {
                egui::lerp(colors[1]..=colors[2], t - 1.)
            })
        })
        .collect();
    ctx.load_texture(
        "Active control gradient",
        egui::ColorImage::new([SIZE; 2], pixels),
        egui::TextureOptions::LINEAR,
    )
}

pub fn rounded_texture(painter: &egui::Painter, rect: Rect, radius: f32, texture: egui::TextureId) {
    painter.add(
        egui::epaint::RectShape::filled(rect, radius, Color32::WHITE).with_texture(
            texture,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        ),
    );
}

pub fn horizon(painter: &egui::Painter, rect: Rect) {
    gradient(
        painter,
        rect,
        [
            FOCUS.gamma_multiply(0.75),
            Color32::from_rgb(105, 90, 127),
            EDGE,
        ],
    );
}

pub fn chrome(fill: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(8)
        .stroke(Stroke::new(1.0_f32, EDGE))
}

pub fn control_surface(
    ui: &Ui,
    response: &egui::Response,
    active: bool,
    radius: f32,
    strength: f32,
) {
    let painter = ui.painter_at(response.rect);
    if response.enabled() {
        if response.is_pointer_button_down_on() || response.hovered() {
            painter.rect_filled(response.rect, radius, HOVER);
        } else if active {
            painter.rect_filled(response.rect, radius, ACTIVE);
        }
        paint_button_fx(ui, response, strength, radius);
        if keyboard_focused(ui, response) {
            painter.rect_stroke(
                response.rect,
                radius,
                Stroke::new(1.0_f32, FOCUS),
                StrokeKind::Inside,
            );
        }
    }
}

pub fn keyboard_focused(ui: &Ui, response: &egui::Response) -> bool {
    response.has_focus()
        && ui.ctx().data(|data| {
            data.get_temp::<bool>(egui::Id::new("keyboard_focus"))
                .unwrap_or(false)
        })
}

pub fn track_focus(ctx: &egui::Context) {
    let source = ctx.input(|input| {
        if input.pointer.any_pressed() {
            Some(false)
        } else if input.key_pressed(egui::Key::Tab) {
            Some(true)
        } else {
            None
        }
    });
    if let Some(keyboard) = source {
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("keyboard_focus"), keyboard));
    }
}

pub fn label(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    if !rect.is_positive() {
        return;
    }
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(size),
        color,
        rect.width(),
    );
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    let point = egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5);
    ui.painter_at(rect).galley(point, galley, color);
}

pub fn action(ui: &mut Ui, text: &str) -> bool {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(13.), TEXT);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(galley.size().x + 18., 29.), egui::Sense::click());
    ui.painter().rect_filled(rect, 6., CHROME);
    control_surface(ui, &response, false, 6., 1.);
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, TEXT);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), text)
    });
    response.clicked()
}

pub fn context_menu(response: &egui::Response) -> egui::Popup<'_> {
    egui::Popup::context_menu(response).frame(chrome(PANEL).inner_margin(6).corner_radius(8))
}

pub fn menu_item(ui: &mut Ui, icon: Icon, text: &str, shortcut: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(242., 34.), egui::Sense::click());
    control_surface(ui, &response, false, 6., 1.);
    image(icon, TEXT).paint_at(
        ui,
        Rect::from_center_size(
            egui::pos2(rect.left() + 17., rect.center().y),
            Vec2::splat(16.),
        ),
    );
    let hint_width = if shortcut.is_empty() { 0. } else { 80. };
    label(
        ui,
        Rect::from_min_max(
            rect.min + egui::vec2(31., 0.),
            rect.max - egui::vec2(9. + hint_width, 0.),
        ),
        text,
        13.,
        TEXT,
    );
    if !shortcut.is_empty() {
        ui.painter_at(rect).text(
            egui::pos2(rect.right() - 9., rect.center().y),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            egui::FontId::proportional(10.),
            MUTED,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), text)
    });
    if response.clicked() {
        ui.close();
        true
    } else {
        false
    }
}

pub const LOGO: &[u8] = include_bytes!("../art/logo.rgba");

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Folder,
    Open,
    Box,
    File,
    Picture,
    Search,
    Camera,
    Globe,
    Solid,
    Material,
    Rendered,
    Layer,
    Cursor,
    Move,
    Rotate,
    Scale,
    Magnet,
    Minimize,
    Maximize,
    Close,
    Down,
    Up,
    Back,
    Forward,
    Visible,
    Hidden,
    Refresh,
    Plus,
    Copy,
    OpenInTab,
    Lightbulb,
    Fog,
    Pencil,
    Play,
    Stop,
}

pub(super) fn image(icon: Icon, color: Color32) -> egui::Image<'static> {
    let source = match icon {
        Icon::Folder => egui::include_image!("../art/folder.svg"),
        Icon::Open => egui::include_image!("../art/folder-open.svg"),
        Icon::Box => egui::include_image!("../art/box.svg"),
        Icon::File => egui::include_image!("../art/file.svg"),
        Icon::Picture => egui::include_image!("../art/image.svg"),
        Icon::Search => egui::include_image!("../art/search.svg"),
        Icon::Camera => egui::include_image!("../art/camera.svg"),
        Icon::Globe => egui::include_image!("../art/globe.svg"),
        Icon::Solid => egui::include_image!("../art/shading-solid.svg"),
        Icon::Material => egui::include_image!("../art/shading-material.svg"),
        Icon::Rendered => egui::include_image!("../art/shading-rendered.svg"),
        Icon::Layer => egui::include_image!("../art/layers.svg"),
        Icon::Cursor => egui::include_image!("../art/mouse-pointer.svg"),
        Icon::Move => egui::include_image!("../art/move.svg"),
        Icon::Rotate => egui::include_image!("../art/rotate-cw.svg"),
        Icon::Scale => egui::include_image!("../art/scaling.svg"),
        Icon::Magnet => egui::include_image!("../art/magnet.svg"),
        Icon::Minimize => egui::include_image!("../art/minus.svg"),
        Icon::Maximize => egui::include_image!("../art/square.svg"),
        Icon::Close => egui::include_image!("../art/x.svg"),
        Icon::Down => egui::include_image!("../art/chevron-down.svg"),
        Icon::Up => egui::include_image!("../art/arrow-up.svg"),
        Icon::Back => egui::include_image!("../art/chevron-left.svg"),
        Icon::Forward => egui::include_image!("../art/chevron-right.svg"),
        Icon::Visible => egui::include_image!("../art/eye.svg"),
        Icon::Hidden => egui::include_image!("../art/eye-off.svg"),
        Icon::Refresh => egui::include_image!("../art/refresh-cw.svg"),
        Icon::Plus => egui::include_image!("../art/plus.svg"),
        Icon::Copy => egui::include_image!("../art/copy.svg"),
        Icon::OpenInTab => egui::include_image!("../art/open-in-tab.svg"),
        Icon::Lightbulb => egui::include_image!("../art/lightbulb.svg"),
        Icon::Fog => egui::include_image!("../art/cloud-fog.svg"),
        Icon::Pencil => egui::include_image!("../art/pencil.svg"),
        Icon::Play => egui::include_image!("../art/play.svg"),
        Icon::Stop => egui::include_image!("../art/stop.svg"),
    };
    egui::Image::new(source)
        .fit_to_exact_size(Vec2::splat(16.))
        .tint(color)
}

pub fn style(ctx: &egui::Context) {
    egui_extras::install_image_loaders(ctx);
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "Liberation Sans".to_owned(),
        egui::FontData::from_static(include_bytes!("../art/LiberationSans.ttf")).into(),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "Liberation Sans".into());
    ctx.set_fonts(fonts);
    let mut style = egui::Style {
        visuals: egui::Visuals::dark(),
        ..Default::default()
    };
    style.visuals.override_text_color = Some(TEXT);
    style.interaction.selectable_labels = false;
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = WELL;
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(31, 30, 39);
    style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(31, 30, 39);
    style.visuals.widgets.hovered.bg_fill = HOVER;
    style.visuals.selection.bg_fill = ACTIVE;
    style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, GOLD);
    style.visuals.widgets.active.bg_fill = ACTIVE;
    style.visuals.widgets.open.bg_fill = CHROME;
    style.visuals.window_stroke = Stroke::new(1.0_f32, EDGE);
    style.visuals.window_corner_radius = egui::CornerRadius::same(10);
    style.visuals.menu_corner_radius = egui::CornerRadius::same(6);
    style.visuals.text_edit_bg_color = Some(WELL);
    style.spacing.button_padding = egui::vec2(4., 1.);
    style.spacing.item_spacing = egui::vec2(6., 6.);
    ctx.set_global_style(style);
}
