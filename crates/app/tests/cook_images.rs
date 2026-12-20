//! A game build should not need a graphics adapter or PhotoCraft.
use astrae_assets::images::{
    self,
    archive::{Metadata, Writer},
};
use std::{fs, process::Command};

#[test]
fn cook_images_cli_understands_custom_roots_and_incremental_updates() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("custom/artwork");
    fs::create_dir_all(&root).unwrap();
    let manifest = dir.path().join("project.astraengine");
    fs::write(&manifest, r#"{"version":1,"asset_root":"custom/artwork"}"#).unwrap();
    let source = root.join("карта.pastrae");
    let file = fs::File::create(&source).unwrap();
    let mut writer = Writer::new(file, false).unwrap();
    // The CLI uses the frame, without interpreting the editor's layer payload.
    writer.add("layers/0", b"authoring").unwrap();
    let pixel = [22, 111, 255, 128];
    let frame = writer.rgba(&pixel).unwrap();
    writer
        .finish(Metadata {
            width: 1,
            height: 1,
            fps: 12,
            frames: vec![frame],
            ..Default::default()
        })
        .unwrap();

    let cook = || {
        let result = Command::new(env!("CARGO_BIN_EXE_astrae"))
            .arg("--cook-assets")
            .arg(&manifest)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    assert!(cook().contains("Собрано 1"));
    let game = images::playback(&source).unwrap().unwrap();
    assert!(game.cooked() && game.get("layers/0", 1024).is_err());
    assert_eq!(game.frame(0).unwrap().get_pixel(0, 0).0, pixel);
    assert!(cook().contains("Без изменений 1"));
    drop(game);
    fs::remove_file(source).unwrap();
    assert!(cook().contains("Удалено 1"));
}
