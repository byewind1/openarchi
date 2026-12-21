use openarchi_core::cad_reference::import_preferences::{self, Preferences};
#[test]
fn cad_defaults_roundtrip_and_invalid_or_newer_files_are_preserved() {
    let root = std::env::temp_dir().join(format!(
        "oa-cad-defaults-{}",
        openarchi_core::storage::new_document_identity()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("cad-import.json");
    let exe = root.join("dwg2dxf");
    std::fs::write(&exe, "converter identity fixture").unwrap();
    let defaults = Preferences {
        converter: exe.display().to_string(),
        fallback_metres_per_unit: 0.001,
        ..Default::default()
    };
    assert_eq!(
        import_preferences::load(&path).unwrap(),
        Preferences::default()
    );
    import_preferences::save(&path, &defaults).unwrap();
    assert_eq!(import_preferences::load(&path).unwrap(), defaults);
    let saved = std::fs::read(&path).unwrap();
    let mut invalid = defaults.clone();
    invalid.fallback_metres_per_unit = f64::NAN;
    assert!(import_preferences::save(&path, &invalid).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    std::fs::remove_file(exe).unwrap();
    assert!(
        import_preferences::load(&path).is_ok(),
        "stale executable is handled by discovery"
    );
    for bytes in [b"corrupt".as_slice(), b"{\"version\":2}".as_slice()] {
        std::fs::write(&path, bytes).unwrap();
        assert!(import_preferences::save(&path, &Preferences::default()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
    assert_eq!(
        std::fs::read_dir(&root).unwrap().count(),
        1,
        "no abandoned temp files"
    );
    std::fs::remove_dir_all(root).unwrap();
}
