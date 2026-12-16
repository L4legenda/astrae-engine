use egui::{Color32, Ui};

use crate::{
    components::{
        empty::{EmptyArt, EmptyState},
        panel::PanelBackground,
    },
    effects::StarPanel,
};

pub(super) fn empty_workspace(ui: &mut Ui) {
    let rect = ui.max_rect().intersect(ui.clip_rect());
    if !rect.is_positive() {
        return;
    }
    PanelBackground::new([
        Color32::from_rgb(15, 17, 22),
        Color32::from_rgb(6, 8, 10),
        Color32::from_rgb(17, 14, 21),
    ])
    .stars(StarPanel::Space)
    .paint(ui, rect);
    let art_height = (rect.height() - 65.).clamp(0., 240.);
    let art_width = (rect.width() - 48.).clamp(0., 440.);
    EmptyState::new("Нет открытых вкладок")
        .title_size(23.)
        .art(EmptyArt::Orbital {
            size: egui::vec2(art_width, art_height),
        })
        .art_offset(19.)
        .show(ui, rect);
}
