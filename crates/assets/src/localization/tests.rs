use super::*;
use crate::dataset::{Dataset, Field, Kind as FieldKind, Record};

fn bilingual() -> Catalog {
    let mut catalog = Catalog::default();
    catalog.add(Language::new("en", "English")).unwrap();
    catalog.ui.insert("play".into(), "Начать".into());
    let rows = catalog.ui_sources();
    catalog.languages[0].set(&rows[0], "Play".into());
    catalog
}

#[test]
fn invalid_and_stale_translations_fall_back_per_string() {
    let mut catalog = bilingual();
    assert!(catalog.add(Language::new("EN", "Дубликат")).is_err());
    assert!(catalog.add(Language::new("../fr", "Invalid")).is_err());
    catalog.add(Language::new("pt-BR", "Português")).unwrap();
    let mut locale = Locale::new(catalog.clone());
    assert_eq!(locale.ui("play", "Fallback"), "Начать");
    assert!(locale.select("en"));
    assert!(!locale.select("xx"));
    assert_eq!(locale.ui("play", "Fallback"), "Play");
    assert_eq!(locale.ui("missing", "Fallback"), "Fallback");
    assert!(locale.select("pt-BR"));
    assert_eq!(locale.ui("play", "Fallback"), "Начать");
    catalog.default_language = "en".into();
    catalog.ui.insert("play".into(), "Играть за {name}".into());
    let row = &catalog.ui_sources()[0];
    assert_eq!(catalog.languages[0].status(row), Status::Review);
    assert_eq!(
        Locale::new(catalog.clone()).ui("play", "x"),
        "Играть за {name}"
    );
    catalog.languages[0].set(row, "Play as {user}".into());
    assert_eq!(catalog.languages[0].status(row), Status::Invalid);
    assert_eq!(
        Locale::new(catalog.clone()).ui("play", "x"),
        "Играть за {name}"
    );
    assert!(placeholders_match("{{a}} {x} {y} {x}", "{y}, {x}: {x}"));
    assert!(!placeholders_match("{x} {x}", "{x}"));
    catalog.languages[0].set(row, "Play as {name}".into());
    assert_eq!(Locale::new(catalog).ui("play", "x"), "Play as {name}");
}

#[test]
fn save_is_atomic_and_detects_external_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    assert_eq!(Catalog::read(root).unwrap().1, Revision::Missing);
    let catalog = bilingual();
    let rev = catalog.save(root, Revision::Missing).unwrap();
    assert_eq!(Catalog::read(root).unwrap(), (catalog.clone(), rev));
    std::fs::write(root.join(FILE), b"external").unwrap();
    assert!(catalog.save(root, rev).is_err());
    assert_eq!(std::fs::read(root.join(FILE)).unwrap(), b"external");
    assert!(Catalog::read(root).is_err());
    assert!(Locale::load(root).is_source());
}

#[test]
fn datasets_keep_ids_asset_paths_and_non_text_values() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = "tables/cards.dataset";
    let mut doc = Dataset::new("Карты".into());
    doc.fields.push(Field::new("ink", "Цвет", FieldKind::Color));
    let mut record = Record {
        id: "red".into(),
        ..Default::default()
    };
    record.set("name", "Красный".into());
    record.set("image", "art/red.png".into());
    record.set("ink", "#ff0000".into());
    doc.records.push(record);
    let rows = doc.translation_sources(root, path);
    assert_eq!(rows.len(), 6);
    let mut catalog = bilingual();
    catalog.default_language = "en".into();
    for row in rows {
        catalog.languages[0].set(&row, "Red".into());
    }
    let translated = doc.clone().localized(root, path, &Locale::new(catalog));
    assert_eq!(doc.title, "Карты");
    assert_eq!(translated.title, "Red");
    let row = translated.record("red").unwrap();
    assert_eq!(row.text("image"), Some("art/red.png"));
    assert_eq!(row.text("ink"), Some("#ff0000"));
    assert_eq!(row.text("name"), Some("Red"));
}
