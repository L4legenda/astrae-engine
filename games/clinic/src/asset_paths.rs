pub use astrae_assets::asset_paths::*;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_redirects_case_dialogues() {
        let root = crate::test_assets_root();
        let logical = "dialogue/cases/ayano_complaint.dialog";
        let resolved = resolve_asset_path(&root, logical).unwrap();
        assert_ne!(resolved, logical);
        assert!(root.join(&resolved).is_file(), "{resolved}");
        let original = original_asset_path(&root, &resolved).unwrap();
        assert_eq!(original, logical);
    }

    #[test]
    fn direct_paths_are_unchanged() {
        let root = crate::test_assets_root();
        assert_eq!(
            resolve_asset_path(&root, "dialogue/intro.dialog").unwrap(),
            "dialogue/intro.dialog"
        );
    }
}
