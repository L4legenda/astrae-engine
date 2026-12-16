use std::path::PathBuf;

use glam::Vec3;

use crate::editor::Editor;

use super::project;

#[test]
fn preview_snapshots_are_removed_when_released() {
    let (project, _) = project();
    let mut editor = Editor::new(project.path(), PathBuf::from("astrae")).unwrap();
    editor
        .add_model("models/crate.glb".into(), Vec3::ZERO)
        .unwrap();

    for _ in 0..5 {
        let (temporary, snapshot) = editor.preview_snapshot().unwrap();
        assert!(snapshot.ends_with("preview.astrae.scene"));
        assert!(snapshot.is_file());
        let directory = temporary.path().to_owned();
        drop(temporary);
        assert!(!snapshot.exists());
        assert!(!directory.exists());
    }
}

#[cfg(unix)]
#[test]
fn launching_previews_the_open_scene_and_cleans_temporary_snapshots() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    let (project, root) = project();
    let player = project.path().join("fake-player.sh");
    fs::write(
        &player,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nexec sleep 60\n",
    )
    .unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    let args_file = {
        let mut path = player.as_os_str().to_owned();
        path.push(".args");
        PathBuf::from(path)
    };

    let mut editor = Editor::new(project.path(), player).unwrap();
    editor
        .add_model("models/crate.glb".into(), Vec3::ZERO)
        .unwrap();
    editor.save(0, "Room.scene".into()).unwrap();
    let root = root.canonicalize().unwrap();
    let scene = root.join("Room.scene");

    // A saved scene is passed directly; no temporary snapshot is created.
    editor.toggle_play().unwrap();
    let args = player_args(&args_file);
    assert_eq!(args[0], "--scene");
    assert_eq!(Path::new(&args[1]), scene.as_path());
    assert_eq!(args[2], "--asset-root");
    assert_eq!(Path::new(&args[3]), root.as_path());
    editor.toggle_play().unwrap();
    assert!(!editor.playing());

    // Unsaved edits still go through a snapshot, which is removed on stop.
    editor.tab().document.nodes[0].visible = false;
    for _ in 0..3 {
        fs::remove_file(&args_file).ok();
        editor.toggle_play().unwrap();
        let args = player_args(&args_file);
        assert_eq!(args[0], "--scene");
        assert!(args[1].ends_with("preview.astrae.scene"));
        let snapshot = Path::new(&args[1]);
        assert!(snapshot.is_file());
        let directory = snapshot.parent().unwrap().to_owned();
        editor.toggle_play().unwrap();
        assert!(!snapshot.exists());
        assert!(!directory.exists());
    }
}

#[cfg(unix)]
fn player_args(path: &std::path::Path) -> Vec<String> {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            let args: Vec<String> = text.lines().map(str::to_owned).collect();
            if args.len() == 4 {
                return args;
            }
        }
        assert!(
            Instant::now() < deadline,
            "fake player did not record its arguments"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
#[test]
fn a_preview_that_exits_by_itself_cleans_its_snapshot() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};

    let (project, _) = project();
    let player = project.path().join("exiting-player.sh");
    fs::write(
        &player,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    let args_file = {
        let mut path = player.as_os_str().to_owned();
        path.push(".args");
        PathBuf::from(path)
    };

    let mut editor = Editor::new(project.path(), player).unwrap();
    editor.toggle_play().unwrap();
    let args = player_args(&args_file);
    let snapshot = PathBuf::from(&args[1]);
    let directory = snapshot.parent().unwrap().to_owned();
    assert!(snapshot.is_file());

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while editor.playing() {
        editor.check_player();
        assert!(
            std::time::Instant::now() < deadline,
            "exiting preview was not noticed"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!snapshot.exists());
    assert!(!directory.exists());
    assert!(!Path::new(&args[1]).exists());
}
