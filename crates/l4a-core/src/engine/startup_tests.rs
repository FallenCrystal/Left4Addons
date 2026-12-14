use super::*;
use tempfile::tempdir;

#[test]
fn open_default_removes_retired_llm_token_and_persists_migrated_filter_config() {
    let dir = tempdir().unwrap();
    let config_dir = dir.path().join("config");
    fs::create_dir_all(&config_dir).unwrap();
    let sealed_path = config_dir.join("llm_token.sealed");
    fs::write(&sealed_path, b"retired-secret").unwrap();

    let loading_dir = dir.path().join("addons-loading");
    let workshop_dir = loading_dir.join("workshop");
    fs::create_dir_all(&workshop_dir).unwrap();
    let settings_path = config_dir.join("settings.toml");
    fs::write(
        &settings_path,
        format!(
            r#"
loadingDir = {:?}
workshopDir = {:?}
disableSteamworksSdk = true

[renameRules]
measureUtf8PathLimit = false

[filter]
enabled = true
mode = "catalog"
enableDirectFlag = false
llmEnabled = true
"#,
            loading_dir.to_string_lossy(),
            workshop_dir.to_string_lossy(),
        ),
    )
    .unwrap();

    let engine = L4aEngine::open_default(dir.path(), Arc::new(NullEventSink)).unwrap();
    assert!(!sealed_path.exists());
    assert!(!engine.config().filter.enabled);
    if cfg!(not(target_os = "windows")) {
        assert!(engine.config().rename_rules.measure_utf8_path_limit);
    }

    let saved = fs::read_to_string(&settings_path).unwrap();
    assert!(!saved.contains("llmEnabled"));
    assert!(!saved.contains(r#"mode = "catalog""#));
    if cfg!(not(target_os = "windows")) {
        assert!(saved.contains("measureUtf8PathLimit = true"));
    }
}
