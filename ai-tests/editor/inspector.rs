use super::*;
use crate::editor::Editor;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Shape};

#[test]
fn one_scrub_is_one_undo_even_after_many_live_updates() {
    let (project, _) = crate::checks::project();
    let mut editor = Editor::new(project.path(), "player".into()).unwrap();
    editor.create();
    let tab = editor.tab();
    tab.selection.replace(Some(Target::Camera));
    tab.document.camera.fov_degrees = 58.5;
    let original = tab.document.clone();
    let initial = tab.undo_len();
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut time = 0.;
    let mut frame = |tab: &mut Tab, events| {
        time += 1. / 60.;
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(340., 240.))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| edit_properties(ui, tab, "обзор", &[]),
        );
        out.textures_delta.clear();
        out
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let out = frame(tab, vec![]);
    let at = out
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(t) if t.galley.text().starts_with("58") => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            _ => None,
        })
        .unwrap();
    for x in [60., -30.] {
        frame(tab, vec![Event::PointerMoved(at)]);
        frame(tab, vec![button(at, true)]);
        for i in 1..=10 {
            let revision = tab.draft_revision();
            frame(
                tab,
                vec![Event::PointerMoved(at + vec2(x * i as f32 / 10., 0.))],
            );
            if i >= 4 {
                assert_ne!(revision, tab.draft_revision());
            }
        }
        frame(tab, vec![button(at + vec2(x, 0.), false)]);
    }
    assert_eq!(tab.undo_len(), initial + 2);
    assert_eq!(tab.document.camera.fov_degrees, 64.5);
    tab.undo();
    assert_eq!(tab.document.camera.fov_degrees, 70.5);
    tab.undo();
    assert_eq!(tab.document, original);
    tab.redo();
    assert_eq!(tab.document.camera.fov_degrees, 70.5);
}
