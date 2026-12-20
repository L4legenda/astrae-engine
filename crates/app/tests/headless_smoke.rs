//! Public-API smoke test for the headless session: load a room, walk to the
//! button, open the door and compare rendered frames.

use std::path::Path;

use astrae::headless::{Input, Session, Step};

fn room() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ai-tests/room/room.json")
}

fn changed_pixels(before: &[u8], after: &[u8]) -> usize {
    before
        .chunks_exact(4)
        .zip(after.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count()
}

#[test]
fn auto_source_detects_native_scenes_and_rooms() {
    let mut session = Session::new(320, 180).unwrap();
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/main.scene");
    let asset_root = scene.parent().unwrap().to_owned();
    let input = Input::Auto(scene);
    session.load(&input, None).unwrap();
    let state = session.state();
    assert_eq!(state["mode"], "scene");
    assert!(state["objects"]["static"].as_u64().unwrap() > 0);
    assert!(state["room"].is_null());
    session.load(&input, Some(&asset_root)).unwrap();
    assert_eq!(session.state(), state);
    assert!(
        session
            .load(&input, Some(&asset_root.join("missing")))
            .is_err()
    );
    assert_eq!(session.state(), state);

    session.load(&Input::Auto(room()), None).unwrap();
    let state = session.state();
    assert_eq!(state["mode"], "play");
    assert_eq!(state["room"]["door"]["open"], false);
}

#[test]
fn camera_changes_are_clamped_and_reported() {
    let mut session = Session::new(320, 180).unwrap();
    session
        .set_camera(Some([1.0, 2.0, 3.0]), Some(450.0), Some(100.0))
        .unwrap();
    let camera = &session.state()["camera"];
    assert_eq!(camera["position"], serde_json::json!([1.0, 2.0, 3.0]));
    assert_eq!(camera["yaw_degrees"], 90.0);
    assert_eq!(camera["pitch_degrees"], 89.0);
    assert!(
        session
            .set_camera(Some([f32::NAN, 0.0, 0.0]), None, None)
            .is_err()
    );
}

#[test]
#[ignore = "requires a graphics device"]
fn headless_room_opens_the_door_and_renders_frames() {
    let mut session = Session::new(480, 270).unwrap();
    session.load(&Input::Room(room()), None).unwrap();
    assert!(session.playing());
    assert_eq!(session.state()["mode"], "play");

    let file = std::env::temp_dir().join("astrae-headless-smoke-open.png");
    assert!(session.screenshot_at_size(&file, 16_384, 16_384).is_err());
    assert_eq!((session.width(), session.height()), (480, 270));
    assert_eq!(session.frames(), 0);
    let closed = session.render().unwrap();
    assert_eq!(closed.len(), 480 * 270 * 4);
    assert!(session.resize(16_384, 16_384).is_err());
    assert_eq!((session.width(), session.height()), (480, 270));
    assert!(
        closed.chunks_exact(4).any(|pixel| pixel != &closed[..4]),
        "the closed door frame is a solid color"
    );

    Step {
        keys: vec!["W".to_owned()],
        ticks: Some(140),
        ..Default::default()
    }
    .apply(&mut session, None)
    .unwrap();
    Step {
        keys: vec!["E".to_owned()],
        ticks: Some(1),
        turn: Some([85.0, 0.0]),
        ..Default::default()
    }
    .apply(&mut session, None)
    .unwrap();
    let state = session.state();
    assert_eq!(state["room"]["door"]["open"], true, "{state}");

    Step {
        ticks: Some(65),
        ..Default::default()
    }
    .apply(&mut session, None)
    .unwrap();
    let state = session.state();
    assert!(
        state["room"]["door"]["height"].as_f64().unwrap() > 2.0,
        "{state}"
    );

    let open = session.render().unwrap();
    assert!(
        changed_pixels(&closed, &open) > closed.len() / 4 / 20,
        "the door movement should change a lot of the frame"
    );
    session.screenshot(&file).unwrap();
    assert_eq!(image::image_dimensions(&file).unwrap(), (480, 270));
    let _ = std::fs::remove_file(&file);
    session.resize(320, 180).unwrap();
    assert_eq!(session.render().unwrap().len(), 320 * 180 * 4);
}
