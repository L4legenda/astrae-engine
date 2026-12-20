use astrae_assets::images::{self, Archive, companion};
use astrae_paint::Book;
use std::{fs, path::Path};

fn image(path: &Path) {
    image::RgbImage::from_pixel(35, 21, image::Rgb([10, 20, 30]))
        .save(path)
        .unwrap();
}

fn save(book: &mut Book, path: &Path) {
    let snapshot = book.snapshot().unwrap();
    let bytes = snapshot.prepare(path).unwrap();
    fs::write(companion(path), bytes.layers).unwrap();
    if let Some(original) = bytes.source {
        fs::write(path, original).unwrap();
    }
    book.saved(&snapshot, bytes.version);
    assert!(!book.dirty());
}

#[test]
fn timeline_and_cook_are_incremental_and_independent_of_layers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data/art");
    fs::create_dir_all(&root).unwrap();
    let manifest = dir.path().join("project.astraengine");
    fs::write(&manifest, r#"{"version":1,"asset_root":"data/art"}"#).unwrap();
    let source = root.join("карточка.png");
    let jpeg = source.with_extension("jpg");
    image(&source);
    image(&jpeg);
    let mut book = Book::open(&source).unwrap();
    Book::open(&jpeg).unwrap();
    assert_ne!(companion(&source), companion(&jpeg));
    let original = fs::read(&source).unwrap();
    book.insert(true).unwrap();
    book.insert(false).unwrap();
    book.live.fill(0, 0, [1., 0., 0., 1.]).unwrap();
    book.set_fps(8);
    save(&mut book, &source);
    assert_eq!(fs::read(&source).unwrap(), original);
    let reopened = Book::open(&source).unwrap();
    assert_eq!(
        (reopened.count(), reopened.current(), reopened.fps()),
        (3, 2, 8)
    );
    let doc = Archive::open(&companion(&source)).unwrap();
    assert_eq!(doc.info().frames[0], doc.info().frames[1]);
    assert_ne!(doc.info().frames[0], doc.info().frames[2]);
    assert_eq!(images::cook_project(&manifest).unwrap().built, 2);
    let warm = images::cook_assets(&root).unwrap();
    assert_eq!((warm.built, warm.reused), (0, 2));
    let game = images::playback(&source).unwrap().unwrap();
    assert!(game.cooked() && game.get("layers/0", 1 << 20).is_err());
    assert_eq!(
        game.frame_at(0.25).unwrap().get_pixel(0, 0).0,
        [255, 0, 0, 255]
    );
    assert_eq!(
        game.frame(0).unwrap(),
        image::open(&source).unwrap().to_rgba8()
    );
    book.select(0).unwrap();
    book.live.fill(0, 0, [0., 1., 0., 1.]).unwrap();
    save(&mut book, &source);
    assert!(images::playback(&source).unwrap().is_none());
    let next = images::cook_assets(&root).unwrap();
    assert_eq!((next.built, next.reused), (1, 1));
    assert_eq!(
        images::load(&source).unwrap().to_rgba8().get_pixel(0, 0).0,
        [0, 255, 0, 255]
    );
    fs::remove_file(companion(&source)).unwrap();
    assert_eq!(images::cook_assets(&root).unwrap().removed, 1);
}

#[test]
fn stale_writes_and_invalid_input_cannot_replace_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("x.png");
    image(&source);
    let mut book = Book::open(&source).unwrap();
    book.live.add_layer();
    let snapshot = book.snapshot().unwrap();
    let output = snapshot.prepare(&source).unwrap();
    book.live.add_layer();
    book.saved(&snapshot, output.version);
    assert!(book.dirty());
    fs::write(&source, b"other editor").unwrap();
    assert!(snapshot.prepare(&source).is_err());
    assert!(images::cook_assets(dir.path()).is_err());
    assert!(Book::open(&source).is_err());
    assert_eq!(fs::read(&source).unwrap(), b"other editor");
    for bytes in [vec![0; 64], output.layers[..30].to_vec(), {
        let mut data = output.layers;
        data[8] = 2;
        data
    }] {
        fs::write(companion(&source), bytes).unwrap();
        assert!(Archive::open(&companion(&source)).is_err());
    }
}

#[test]
fn layer_metadata_never_recompresses_a_jpeg_and_standalone_copies_still_cook() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("portrait.jpg");
    image(&original);
    let mut book = Book::open(&original).unwrap();
    let before = fs::read(&original).unwrap();
    book.live
        .layer_command("layer.renameLayer", serde_json::json!({"name":"Портрет"}))
        .unwrap();
    let snapshot = book.snapshot().unwrap();
    let output = snapshot.prepare(&original).unwrap();
    assert!(output.source.is_none());
    save(&mut book, &original);
    assert_eq!(fs::read(&original).unwrap(), before);
    let standalone = dir.path().join("copy.pastrae");
    fs::copy(companion(&original), &standalone).unwrap();
    assert_eq!(images::cook_assets(dir.path()).unwrap().built, 2);
    let mut solo = Book::open(&standalone).unwrap();
    assert_eq!(solo.live.active_layer().unwrap().name, "Портрет");
    solo.live.fill(4, 3, [0., 0., 1., 1.]).unwrap();
    save(&mut solo, &standalone);
    assert_eq!(images::cook_assets(dir.path()).unwrap().built, 1);
    assert_eq!(
        images::load(&standalone)
            .unwrap()
            .to_rgba8()
            .get_pixel(4, 3)
            .0,
        [0, 0, 255, 255]
    );
    assert_eq!(fs::read(&original).unwrap(), before);
}

#[test]
fn maximum_side_is_validated_before_creating_layers() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("banner.png");
    image::RgbaImage::new(8193, 1).save(&path).unwrap();
    assert!(Book::open(&path).is_err());
    assert!(!companion(&path).exists());
    image::RgbaImage::new(8192, 1).save(&path).unwrap();
    assert_eq!(Book::open(&path).unwrap().live.size().width, 8192);
}

#[test]
fn a_failed_frame_cannot_replace_a_working_game_asset() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("animation.png");
    image(&png);
    let mut book = Book::open(&png).unwrap();
    book.insert(false).unwrap();
    book.live.fill(0, 0, [1., 0., 0., 1.]).unwrap();
    save(&mut book, &png);
    let native = companion(&png);
    assert_eq!(images::cook_assets(dir.path()).unwrap().built, 1);
    let cache = dir.path().join(".astrae-engine/cooked");
    let output = fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|ext| ext == "pastraeb"))
        .unwrap();
    let before = fs::read(&output).unwrap();
    let archive = Archive::open(&native).unwrap();
    let key = &archive.info().frames[1];
    let compressed = archive.get(key, 1 << 20).unwrap();
    let mut bytes = fs::read(&native).unwrap();
    let at = bytes
        .windows(compressed.len())
        .position(|block| block == compressed)
        .unwrap();
    bytes[at] ^= 1;
    // Force equal length and mtime, like a sync tool restoring an older version.
    #[cfg(unix)]
    let modified = native.metadata().unwrap().modified().unwrap();
    let replacement = dir.path().join("replacement");
    fs::write(&replacement, bytes).unwrap();
    #[cfg(unix)]
    fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::rename(replacement, &native).unwrap();
    assert!(images::cook_assets(dir.path()).is_err());
    assert_eq!(fs::read(&output).unwrap(), before);
    assert!(images::playback(&png).unwrap().is_none());
    assert!(
        !fs::read_dir(cache)
            .unwrap()
            .flatten()
            .any(|e| e.path().extension().is_some_and(|ext| ext == "tmp"))
    );
    let game = images::playback(&output).unwrap().unwrap();
    assert_eq!(game.frame(1).unwrap().get_pixel(0, 0).0, [255, 0, 0, 255]);
}

#[test]
fn registry_tracks_standalone_documents_but_indexes_a_pair_once() {
    use astrae_assets::registry::{Scanner, index};
    use std::collections::BTreeSet;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let photo = root.join("photo.png");
    image(&photo);
    Book::open(&photo).unwrap();
    fs::copy(companion(&photo), root.join("original.pastrae")).unwrap();
    let mut scanner = Scanner::new(root).unwrap();
    let changes = scanner.run(None).unwrap();
    assert_eq!(
        changes.hashed,
        fs::metadata(&photo).unwrap().len()
            + fs::metadata(root.join("original.pastrae")).unwrap().len()
    );
    let initial = index(root).unwrap();
    let uid = initial.uid("original.pastrae").unwrap();
    assert!(initial.uid("photo.png").is_some());
    assert_eq!(initial.uid("photo.png.pastrae"), None);
    fs::rename(root.join("original.pastrae"), root.join("copy.pastrae")).unwrap();
    scanner.run(None).unwrap();
    assert_eq!(
        index(root).unwrap().resolve("original.pastrae", Some(uid)),
        "copy.pastrae"
    );

    // An external rename changes only the source, with no notification about
    // the orphan document. It still needs to appear and disappear correctly.
    let paths = BTreeSet::from(["photo.png".into()]);
    fs::rename(&photo, root.join(".temporary")).unwrap();
    scanner.run(Some(&paths)).unwrap();
    let orphan = index(root).unwrap();
    let path = "photo.png.pastrae";
    let orphan_uid = orphan.uid(path).unwrap();
    assert_eq!(orphan.resolve(path, Some(orphan_uid)), path);
    fs::rename(root.join(".temporary"), &photo).unwrap();
    scanner.run(Some(&paths)).unwrap();
    let restored = index(root).unwrap();
    assert_ne!(restored.resolve(path, Some(orphan_uid)), path);
    assert_eq!(restored.uid("photo.png"), initial.uid("photo.png"));
    assert_eq!(scanner.run(None).unwrap().hashed, 0);
}
