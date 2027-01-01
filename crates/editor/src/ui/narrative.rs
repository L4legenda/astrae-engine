//! Document tabs for dialogues, character cards and custom datasets.
mod asset_picker;
mod character;
mod chrome;
mod dataset;
pub(crate) use chrome::toolbar;
mod graph;
mod long_text;
mod picker;
mod preview;
mod variables;
mod widgets;

use crate::documents::Content;
use crate::{
    editor::{
        Editor,
        narrative::{Popup, StoryTab},
    },
    theme::{self, AMBER, BLUE, CHROME, EDGE, FOCUS, Icon, MUTED, OK, PANEL, TEXT, WELL},
    thumbnails::{Kind, Thumbnails},
};
use astrae_assets::files;
use astrae_dialogue::{
    Character, NodeKind, TextAlign, TextFormat,
    runtime::{DialogueAction, DialoguePhase},
    text,
};
use egui::{Align, Color32, Frame, Layout, Rect, RichText, Stroke, Ui, UiBuilder};
use std::path::{Path, PathBuf};

pub(super) const TOOLBAR_HEIGHT: f32 = 50.;

const ADD: [(NodeKind, &str); 3] = [
    (NodeKind::Line, "+ Реплика"),
    (NodeKind::End, "+ Конец"),
    (NodeKind::Jump, "+ Другой диалог"),
];

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn run_format(f: &TextFormat, base: &TextFormat, scale: f32) -> egui::TextFormat {
    let col = f.color.map_or(TEXT, |[r, g, b]| Color32::from_rgb(r, g, b));
    let line = Stroke::new(scale, col);
    let size = f.font_size * scale;
    let mut format = egui::TextFormat {
        font_id: egui::FontId::proportional(size),
        line_height: Some(size * base.normalized().line_height),
        color: col,
        underline: if f.underline { line } else { Stroke::NONE },
        strikethrough: if f.strikethrough { line } else { Stroke::NONE },
        ..Default::default()
    };
    format.font_id.family = match (f.bold, f.italic) {
        (true, true) => egui::FontFamily::Name("NarrativeBoldItalic".into()),
        (true, false) => egui::FontFamily::Name("NarrativeBold".into()),
        (false, true) => egui::FontFamily::Name("NarrativeItalic".into()),
        _ => egui::FontFamily::Proportional,
    };
    format
}

pub(super) fn formatted(
    text: &str,
    base: &TextFormat,
    spans: &[text::TextSpan],
    scale: f32,
    visible: usize,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob {
        halign: text_align(base),
        justify: base.alignment == TextAlign::Justified,
        ..Default::default()
    };
    for (content, f) in text::styled_runs(text, base, spans, visible) {
        let format = run_format(&f, base, scale);
        job.append(content, 0., format);
    }
    job
}

fn text_align(format: &TextFormat) -> Align {
    match format.alignment {
        TextAlign::Right => Align::RIGHT,
        TextAlign::Center => Align::Center,
        _ => Align::LEFT,
    }
}

// TextEdit expects every character in its current buffer to have a cursor
// position. A newly pasted tag is decoded only after the edit is committed.
fn edit_layout(
    value: &str,
    base: &TextFormat,
    spans: &[text::TextSpan],
    scale: f32,
    width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob {
        halign: text_align(base),
        justify: base.alignment == TextAlign::Justified,
        ..Default::default()
    };
    job.wrap.max_width = width;
    for span in text::runs(value, base, spans) {
        job.append(
            &value[span.start..span.end],
            0.,
            run_format(&span.format, base, scale),
        );
    }
    job
}

fn portrait(ui: &mut Ui, images: &mut Thumbnails, root: &Path, path: &str, size: f32) {
    let rect = ui
        .allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover())
        .0;
    ui.painter().rect_filled(rect, 8., WELL);
    if let Some(tex) = images.image(ui.ctx(), root, Path::new(path), Kind::Image, None) {
        let s = tex.resolution_vec2();
        egui::Image::new((tex.id(), s)).corner_radius(6.).paint_at(
            ui,
            Rect::from_center_size(rect.center(), s * (size / s.max_elem())),
        );
    } else {
        crate::components::icon::paint(ui, Icon::Character, MUTED, rect.center(), size * 0.5);
    }
}

struct Assets<'a> {
    root: &'a Path,
    revision: u64,
    entries: &'a [crate::files::Entry],
    images: &'a mut Thumbnails,
    people: &'a mut std::collections::HashMap<PathBuf, Option<Character>>,
    unsaved: std::collections::HashMap<PathBuf, Character>,
    catalog: &'a astrae_dialogue::conditions::Catalog,
}

impl Assets<'_> {
    fn character(&mut self, path: &str) -> Option<&Character> {
        let path = Path::new(path);
        if let Some(c) = self.unsaved.get(path) {
            return Some(c);
        }
        self.people
            .entry(path.to_owned())
            .or_insert_with(|| match Content::read(self.root, path) {
                Ok(Content::Character(c)) => Some(c),
                _ => None,
            })
            .as_ref()
    }

    fn avatar(&mut self, ui: &Ui, rect: Rect, path: Option<&str>, name: &str) {
        let radius = rect.width() * 0.5;
        ui.painter().circle_filled(rect.center(), radius, WELL);
        if let Some(path) = path
            && let Some(tex) =
                self.images
                    .image(ui.ctx(), self.root, Path::new(path), Kind::Image, None)
        {
            let size = tex.resolution_vec2();
            let contained =
                Rect::from_center_size(rect.center(), size * (rect.width() / size.max_elem()));
            egui::Image::new((tex.id(), size))
                .corner_radius(radius * 0.58)
                .paint_at(ui, contained);
        } else {
            let empty = name.is_empty();
            let first = name
                .chars()
                .next()
                .unwrap_or('+')
                .to_uppercase()
                .to_string();
            widgets::label(
                ui,
                rect.center(),
                egui::Align2::CENTER_CENTER,
                first,
                radius * if empty { 1.2 } else { 1. },
                if empty { FOCUS } else { BLUE },
            );
        }
    }
}

pub(crate) fn show(ui: &mut Ui, editor: &mut Editor) {
    let ws = &mut editor.stories;
    let Some(id) = ws.active else { return };
    let Some(index) = ws.tabs.iter().position(|t| t.id == id) else {
        return;
    };
    if ws.assets_revision != editor.browser.revision {
        ws.people.clear();
        ws.assets_revision = editor.browser.revision;
    }
    ws.images.focus(
        ui.ctx(),
        editor.browser.revision,
        Path::new(""),
        "portraits",
        0..1,
    );
    let root = &editor.root;
    let entries = &editor.browser.entries;
    let unsaved = ws
        .tabs
        .iter()
        .filter_map(|t| match &t.content {
            Content::Character(c) => Some((t.path.clone(), c.clone())),
            _ => None,
        })
        .collect();
    let tab = &mut ws.tabs[index];
    let mut assets = Assets {
        root,
        revision: editor.browser.revision,
        entries,
        images: &mut ws.images,
        people: &mut ws.people,
        unsaved,
        catalog: &ws.catalog,
    };
    if matches!(tab.content, Content::Dialogue(_))
        && tab.popup.is_none()
        && tab.graph.text_edit.is_none()
        && tab.graph.preview.is_none()
        && !ws.show_variables
        && !editor.browser.visible
        && editor.dialog.is_none()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
    {
        tab.popup = Some(if tab.graph.link.is_some() {
            Popup::Targets
        } else {
            Popup::Find
        });
    }
    let mut open = None;
    let mut preview_command = None;
    let mut exit = false;
    ui.push_id(("narrative", id), |ui| {
        ui.set_min_size(ui.available_size());
        let full = ui.max_rect();
        widgets::gradient(ui, full, 0., theme::PANEL_STOPS);
        let canvas = Rect::from_min_max(full.min, full.max - egui::vec2(0., 31.));
        if !canvas.is_positive() {
            return;
        }
        let mut stage = ui.new_child(UiBuilder::new().max_rect(canvas));
        stage.set_clip_rect(canvas.intersect(ui.clip_rect()));
        if tab.graph.text_edit.is_some()
            || tab.graph.preview.is_some()
            || tab.popup.is_some()
            || ws.show_variables
        {
            stage.disable();
            stage.set_opacity(1.);
        }
        if matches!(tab.content, Content::Dataset(_)) {
            dataset::show(&mut stage, tab, &mut assets);
        } else if matches!(tab.content, Content::Character(_)) {
            character::show(&mut stage, tab, &mut assets);
        } else {
            open = graph::show(&mut stage, tab, &mut assets);
        }
        chrome::footer(ui, tab, canvas, ws.show_variables, assets.catalog);
        if let Some(session) = tab.graph.text_edit.take() {
            exit = long_text::show(ui.ctx(), tab, session, &mut assets);
        } else if tab.graph.preview.is_some() {
            preview_command = preview::show(ui, tab, &mut assets, &mut ws.tests);
        } else if !ws.show_variables {
            match tab.popup {
                Some(Popup::Speaker(_) | Popup::Dialogue(_) | Popup::Portrait(_)) => {
                    open = picker::show(ui, tab, &mut assets).or_else(|| open.take());
                }
                Some(Popup::Targets | Popup::Find | Popup::Issues) => {
                    graph::navigate(ui, tab, &mut assets)
                }
                Some(target @ (Popup::Image(_) | Popup::DataAsset(_))) => {
                    asset_picker::show(ui, tab, &mut assets, target)
                }
                Some(Popup::DataField(index)) => dataset::field_dialog(ui, tab, index),
                _ => {}
            }
        }
    });
    if ws.tabs[index].graph.preview.is_none()
        && matches!(ws.tabs[index].content, Content::Dialogue(_))
        && (ws.show_variables || matches!(ws.tabs[index].popup, Some(Popup::Condition(..))))
    {
        variables::show(ui, ws, root, &mut editor.status);
    }
    match preview_command {
        Some(preview::Command::Restart) => {
            let result = editor.preview_story();
            editor.report(result);
        }
        Some(preview::Command::Reveal(path, node)) => {
            let result = editor.open(path);
            if result.is_ok()
                && let Some(tab) = editor.stories.current_mut()
            {
                tab.graph.focus_node = Some((node, None));
            }
            editor.report(result);
        }
        None => {}
    }
    if exit {
        editor.request_exit();
    }
    if let Some(path) = open {
        let result = editor.open(path);
        editor.report(result);
    }
}
