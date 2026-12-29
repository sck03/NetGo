use super::Preferences;

#[test]
fn presentation_preferences_survive_restart() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/desktop-preferences")
        .join(std::process::id().to_string());
    std::fs::create_dir_all(&root).unwrap();
    let settings = Preferences {
        dark: Some(true),
        quality: 3,
        prefer_av1: true,
    };
    settings.save(&root).unwrap();
    let loaded = Preferences::load(&root);
    assert_eq!(loaded.dark, Some(true));
    assert_eq!(loaded.quality, 3);
    assert!(loaded.prefer_av1);

    Preferences {
        dark: None,
        quality: 99,
        prefer_av1: false,
    }
    .save(&root)
    .unwrap();
    let loaded = Preferences::load(&root);
    assert_eq!(loaded.dark, None);
    assert_eq!(loaded.quality, 0);

    std::fs::write(root.join("preferences.json"), b"invalid").unwrap();
    let loaded = Preferences::load(&root);
    assert_eq!(loaded.dark, None);
    assert_eq!(loaded.quality, 0);
    assert!(!loaded.prefer_av1);
    std::fs::remove_file(root.join("preferences.json")).unwrap();
    std::fs::remove_dir(root).unwrap();
}
