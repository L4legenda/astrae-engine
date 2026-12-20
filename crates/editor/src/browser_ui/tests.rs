use super::*;

#[test]
fn catalog_search_uses_the_current_subtree_and_catalog_revision() {
    let root = tempfile::tempdir().unwrap();
    for file in ["a/deep/item.glb", "b/item.glb"] {
        let path = root.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, []).unwrap();
    }
    let mut browser = Browser::new(root.path()).unwrap();
    let mut listing = Listing::default();
    browser.enter("a".into());
    browser.query = " ITEM ".into();
    listing.update(&browser);
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(
        browser.entries[listing.entries[0]].path,
        Path::new("a/deep/item.glb")
    );

    browser.query = " Контейнер ".into();
    listing.update(&browser);
    assert!(listing.entries.is_empty());
    browser.catalog.push(crate::project_manifest::CatalogItem {
        asset: "a/deep/item.glb".into(),
        uid: None,
        label: "Контейнер".into(),
        category: "Модели".into(),
    });
    browser.catalog_revision += 1;
    listing.update(&browser);
    assert_eq!(listing.entries.len(), 1);
    browser.enter("b".into());
    listing.update(&browser);
    assert!(browser.query.is_empty());
    assert_eq!(listing.entries.len(), 1);
    browser.back();
    browser.query = "a/deep".into();
    listing.update(&browser);
    assert_eq!(listing.entries.len(), 2);
    browser.forward();
    assert!(browser.query.is_empty());
}

#[test]
fn listing_updates_after_navigation_search_and_refresh() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("models")).unwrap();
    std::fs::write(root.path().join("models/crate.glb"), []).unwrap();
    let mut browser = Browser::new(root.path()).unwrap();
    let mut listing = Listing::default();
    listing.update(&browser);
    assert_eq!(listing.folder_count, 1);
    assert_eq!(listing.children[Path::new("")], [PathBuf::from("models")]);

    browser.enter("models".into());
    listing.update(&browser);
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(
        browser.entries[listing.entries[0]].path,
        Path::new("models/crate.glb")
    );
    browser.query = "sphere".into();
    listing.update(&browser);
    assert!(listing.entries.is_empty());

    std::fs::write(root.path().join("models/sphere.fbx"), []).unwrap();
    browser.entries = crate::files::scan(root.path()).unwrap();
    browser.revision += 1;
    listing.update(&browser);
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(
        browser.entries[listing.entries[0]].path,
        Path::new("models/sphere.fbx")
    );
}
