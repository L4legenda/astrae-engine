//! Visual tokens, frames and paint primitives from the Bevy Editor theme.
use egui::{Color32, Frame, Rect, Stroke, Ui, Vec2};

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

pub fn keyboard_focused(ui: &Ui, response: &egui::Response) -> bool {
    response.has_focus() && focus_from_keyboard(ui)
}

pub fn focus_from_keyboard(ui: &Ui) -> bool {
    ui.data(|data| {
        data.get_temp::<bool>(egui::Id::unique("keyboard_focus"))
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
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("keyboard_focus"), keyboard));
    }
}

pub use astrae_platform::window::LOGO;
#[cfg(target_os = "macos")]
pub use astrae_platform::window::LOGO_SIDE;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Folder,
    Open,
    Box,
    File,
    Picture,
    Search,
    Star,
    Camera,
    Globe,
    Solid,
    Material,
    Rendered,
    Layer,
    Character,
    Dialogue,
    Dataset,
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
    Brush,
    Erase,
    Hand,
    Bucket,
    Pipette,
    FlipHorizontal,
    FlipVertical,
    SelectionEllipse,
    Lasso,
    Polygon,
    Wand,
    Marquee,
    Mask,
    Gradient,
    Square,
    Pencil,
    Trash,
    Hash,
    Flag,
    ChevronUp,
    Checked,
    Message,
    Branch,
    Save,
    Fit,
    Sliders,
    Settings,
    Monitor,
    Alert,
    Check,
    Person,
    Pose,
    More,
    Filter,
    Redo,
    Undo,
    Hammer,
    Play,
    PlayScene,
    Pause,
    Stop,
}

pub(super) fn image(icon: Icon, color: Color32) -> egui::Image<'static> {
    let source = match icon {
        Icon::Folder => egui::include_image!("../art/folder.svg"),
        Icon::Open => egui::include_image!("../art/folder-open.svg"),
        Icon::Box => egui::include_image!("../art/box.svg"),
        Icon::File => egui::include_image!("../art/file.svg"),
        Icon::Picture => egui::include_image!("../art/image.svg"),
        Icon::Star => egui::include_image!("../art/star.svg"),
        Icon::Search => egui::include_image!("../art/search.svg"),
        Icon::Camera => egui::include_image!("../art/camera.svg"),
        Icon::Globe => egui::include_image!("../art/globe.svg"),
        Icon::Solid => egui::include_image!("../art/shading-solid.svg"),
        Icon::Material => egui::include_image!("../art/shading-material.svg"),
        Icon::Rendered => egui::include_image!("../art/shading-rendered.svg"),
        Icon::Dialogue => egui::include_image!("../art/asset-dialogue.svg"),
        Icon::Dataset => egui::include_image!("../art/asset-dataset.svg"),
        Icon::Character => egui::include_image!("../art/asset-character.svg"),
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
        Icon::Brush => egui::include_image!("../art/brush.svg"),
        Icon::Erase => egui::include_image!("../art/eraser.svg"),
        Icon::Hand => egui::include_image!("../art/hand.svg"),
        Icon::Bucket => egui::include_image!("../art/paint-bucket.svg"),
        Icon::Pipette => egui::include_image!("../art/pipette.svg"),
        Icon::FlipHorizontal => egui::include_image!("../art/flip-horizontal.svg"),
        Icon::FlipVertical => egui::include_image!("../art/flip-vertical.svg"),
        Icon::SelectionEllipse => egui::include_image!("../art/marquee-ellipse.svg"),
        Icon::Lasso => egui::include_image!("../art/lasso.svg"),
        Icon::Polygon => egui::include_image!("../art/lasso-polygon.svg"),
        Icon::Wand => egui::include_image!("../art/wand.svg"),
        Icon::Marquee => egui::include_image!("../art/marquee.svg"),
        Icon::Mask => egui::include_image!("../art/mask.svg"),
        Icon::Gradient => egui::include_image!("../art/gradient.svg"),
        Icon::Square => egui::include_image!("../art/square.svg"),
        Icon::Pencil => egui::include_image!("../art/pencil.svg"),
        Icon::Undo => egui::include_image!("../art/undo-2.svg"),
        Icon::Redo => egui::include_image!("../art/redo-2.svg"),
        Icon::Message => egui::include_image!("../art/message-lines.svg"),
        Icon::Branch => egui::include_image!("../art/branch.svg"),
        Icon::Save => egui::include_image!("../art/save.svg"),
        Icon::Fit => egui::include_image!("../art/fit-view.svg"),
        Icon::Sliders => egui::include_image!("../art/sliders.svg"),
        Icon::Settings => egui::include_image!("../art/settings.svg"),
        Icon::Monitor => egui::include_image!("../art/monitor.svg"),
        Icon::Alert => egui::include_image!("../art/triangle-alert.svg"),
        Icon::Check => egui::include_image!("../art/check.svg"),
        Icon::Pose => egui::include_image!("../art/pose.svg"),
        Icon::Person => egui::include_image!("../art/person.svg"),
        Icon::More => egui::include_image!("../art/more-horizontal.svg"),
        Icon::Filter => egui::include_image!("../art/filter.svg"),
        Icon::Checked => egui::include_image!("../art/check-square.svg"),
        Icon::ChevronUp => egui::include_image!("../art/chevron-up.svg"),
        Icon::Flag => egui::include_image!("../art/flag.svg"),
        Icon::Hash => egui::include_image!("../art/hash.svg"),
        Icon::Trash => egui::include_image!("../art/trash-2.svg"),
        Icon::Hammer => egui::include_image!("../art/hammer.svg"),
        Icon::Play => egui::include_image!("../art/play.svg"),
        Icon::PlayScene => egui::include_image!("../art/play-scene.svg"),
        Icon::Pause => egui::include_image!("../art/pause.svg"),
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
    for (name, bytes) in [
        (
            "NarrativeBold",
            include_bytes!("../art/LiberationSans-Bold.ttf").as_slice(),
        ),
        (
            "NarrativeItalic",
            include_bytes!("../art/LiberationSans-Italic.ttf").as_slice(),
        ),
        (
            "NarrativeBoldItalic",
            include_bytes!("../art/LiberationSans-BoldItalic.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_static(bytes).into());
        let mut faces = fonts.families[&egui::FontFamily::Proportional].clone();
        faces.insert(0, name.into());
        fonts
            .families
            .insert(egui::FontFamily::Name(name.into()), faces);
    }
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

    // Filtering lists and folding the scene tree can put a different item in the same rect.
    #[cfg(debug_assertions)]
    ctx.all_styles_mut(|style| style.debug.warn_if_rect_changes_id = false);
}
