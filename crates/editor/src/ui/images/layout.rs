//! All sizes are egui points. Keep the hit targets and the surface used for
//! zoom, painting and drops in the same coordinate system at every density.
use super::*;

pub(super) struct Workspace {
    pub toolbar: Rect,
    pub status: Rect,
    pub body: Rect,
    pub rail: Rect,
    pub inspector: Rect,
    pub canvas: Rect,
}

pub fn compact(body: Rect) -> bool {
    body.width() < 840. || body.height() < 320.
}

pub fn navigator(panel: Rect) -> bool {
    panel.width() >= 220. && panel.height() >= 420.
}

impl Workspace {
    pub fn new(
        area: Rect,
        editing: bool,
        width: f32,
        collapsed: bool,
        compact_layers: bool,
    ) -> Self {
        let toolbar = area.with_max_y(area.top() + BAR);
        let info = if area.height() < 380. { 26. } else { INFO };
        let status = area.with_min_y(area.bottom() - info);
        let body = Rect::from_min_max(toolbar.left_bottom(), status.right_top());
        let small = compact(body);
        let rail_width = if !editing {
            0.
        } else if body.height() < 300. {
            76.
        } else {
            TOOLS
        };
        let rail = body.with_max_x(body.left() + rail_width);
        let visible = editing && if small { compact_layers } else { !collapsed };
        let max_width = body.width() - rail_width - if small { 190. } else { 320. };
        let width = if visible {
            width.clamp(220., 600.).min(max_width.max(0.))
        } else {
            0.
        };
        let inspector = body.with_min_x(body.right() - width);
        let canvas = Rect::from_min_max(rail.right_top(), inspector.left_bottom());
        Self {
            toolbar,
            status,
            body,
            rail,
            inspector,
            canvas,
        }
    }
}

pub fn tool(rail: Rect, index: usize) -> Rect {
    let two_columns = rail.width() > TOOLS;
    let side = if rail.height() < 416. { 28. } else { 34. };
    let stride = side + if side < 32. { 3. } else { 8. };
    let row = if two_columns { index / 2 } else { index };
    let x = if two_columns {
        (index % 2) as f32 * 34. - 17.
    } else {
        0.
    };
    let center = pos2(
        rail.center().x + x,
        rail.top() + 8. + side / 2. + row as f32 * stride,
    );
    Rect::from_center_size(center, Vec2::splat(side))
}

pub fn history(rail: Rect, index: usize) -> Rect {
    if rail.height() < 332. {
        let center = rail.center_bottom()
            + vec2(
                (index as f32 - 0.5) * (rail.width() / 2.),
                if rail.width() > TOOLS { -62. } else { -84. },
            );
        Rect::from_center_size(center, Vec2::splat((rail.width() / 2. - 2.).min(28.)))
    } else {
        Rect::from_center_size(
            rail.center_bottom() + vec2(0., -119. + index as f32 * 34.),
            vec2(30., 29.),
        )
    }
}

/// Rows for reset/swap, then front/back swatches. At very small heights
/// use the extra column for reset and swap instead of pushing tools out.
pub fn colors(rail: Rect) -> [Rect; 4] {
    let wide = rail.width() > TOOLS;
    let origin = rail.left_bottom();
    let reset = origin + if wide { vec2(7., -43.) } else { vec2(8., -65.) };
    let swap = reset + if wide { vec2(0., 21.) } else { vec2(21., 0.) };
    let front = origin
        + if wide {
            vec2(30., -43.)
        } else {
            vec2(9., -46.)
        };
    [
        Rect::from_min_size(reset, Vec2::splat(17.)),
        Rect::from_min_size(swap, Vec2::splat(17.)),
        Rect::from_min_size(front, Vec2::splat(22.)),
        Rect::from_min_size(front + Vec2::splat(14.), Vec2::splat(22.)),
    ]
}
