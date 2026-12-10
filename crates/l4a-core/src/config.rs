use crate::error::CoreError;
use l4a_protocol::AppConfig;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub runtime_dir: PathBuf,
    pub hooks_dir: PathBuf,
    pub config_dir: PathBuf,
    pub settings_path: PathBuf,
    pub mirrors_path: PathBuf,
    pub db_path: PathBuf,
    pub cache_dir: PathBuf,
    pub image_cache_dir: PathBuf,
    pub download_cache_dir: PathBuf,
    pub hook_cache_dir: PathBuf,
    pub filters_dir: PathBuf,
    pub filter_repo_dir: PathBuf,
    pub filter_venv_dir: PathBuf,
    pub filter_webgpu_venv_dir: PathBuf,
    pub filter_runner_path: PathBuf,
}

impl AppPaths {
    pub fn from_runtime_dir(runtime_dir: impl AsRef<Path>) -> Self {
        let root = runtime_dir.as_ref().to_path_buf();
        let hooks_dir = root.join("hooks");
        let config_dir = root.join("config");
        let cache_dir = root.join("cache");
        let filters_dir = root.join("filters");
        Self {
            runtime_dir: root.clone(),
            hooks_dir,
            settings_path: config_dir.join("settings.toml"),
            mirrors_path: config_dir.join("mirrors.json"),
            db_path: root.join("l4a_v2.db"),
            image_cache_dir: cache_dir.join("images"),
            download_cache_dir: cache_dir.join("downloading"),
            hook_cache_dir: cache_dir.join("hook"),
            filter_repo_dir: filters_dir.join("Left4Filters"),
            filter_venv_dir: filters_dir.join("venv"),
            filter_webgpu_venv_dir: filters_dir.join("venv-webgpu"),
            filter_runner_path: filters_dir.join("l4a_filter_runner.py"),
            config_dir,
            cache_dir,
            filters_dir,
        }
    }

    pub fn ensure_dirs(&self) -> Result<(), CoreError> {
        fs::create_dir_all(&self.runtime_dir)?;
        fs::create_dir_all(&self.hooks_dir)?;
        fs::create_dir_all(&self.config_dir)?;
        fs::create_dir_all(&self.cache_dir)?;
        fs::create_dir_all(&self.image_cache_dir)?;
        fs::create_dir_all(&self.download_cache_dir)?;
        fs::create_dir_all(&self.hook_cache_dir)?;
        fs::create_dir_all(&self.filters_dir)?;
        Ok(())
    }
}

pub(crate) fn normalize_filter_preset_params(cfg: &mut l4a_protocol::ClientFilterConfig) {
    use l4a_protocol::{FilterModelParams, FilterPresetId};

    cfg.local_params = cfg.local_params.sanitized();
    if cfg.preset != FilterPresetId::Custom {
        let preset_defaults = cfg.preset.default_params().sanitized();
        let base_defaults = FilterModelParams::default();
        if cfg.local_params == preset_defaults {
            // Already matches preset defaults
        } else if cfg.local_params == base_defaults && preset_defaults != base_defaults {
            cfg.local_params = preset_defaults;
        } else {
            cfg.preset = FilterPresetId::Custom;
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyFilterMigration {
    pub(crate) legacy_catalog_mode: bool,
    pub(crate) legacy_llm_only_routing: bool,
}

impl LegacyFilterMigration {
    pub(crate) fn any(self) -> bool {
        self.legacy_catalog_mode || self.legacy_llm_only_routing
    }
}

pub(crate) fn load_config_with_migration(
    path: &Path,
) -> Result<(AppConfig, LegacyFilterMigration), CoreError> {
    if !path.exists() {
        return Ok((AppConfig::default(), LegacyFilterMigration::default()));
    }
    let content = fs::read_to_string(path)?;
    let mut cfg =
        toml::from_str::<AppConfig>(&content).map_err(|e| CoreError::Config(e.to_string()))?;
    let mut migration = LegacyFilterMigration::default();
    if let Ok(raw) = toml::from_str::<toml::Value>(&content) {
        if let Some(filter_tbl) = raw.get("filter").and_then(toml::Value::as_table) {
            let was_enabled = cfg.filter.enabled;
            let legacy_catalog = filter_tbl
                .get("mode")
                .and_then(toml::Value::as_str)
                .is_some_and(|mode| mode == "catalog");
            let legacy_llm_enabled = filter_tbl
                .get("llmEnabled")
                .or_else(|| filter_tbl.get("llm_enabled"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);

            if was_enabled && legacy_catalog {
                cfg.filter.enabled = false;
                migration.legacy_catalog_mode = true;
                tracing::warn!(
                    "Legacy filter mode = \"catalog\" was removed; pausing content filtering until a Local or Custom Endpoint backend is configured"
                );
            }
            if was_enabled && legacy_llm_enabled && !cfg.filter.enable_direct_flag {
                cfg.filter.enabled = false;
                migration.legacy_llm_only_routing = true;
                tracing::warn!(
                    "Legacy LLM-only filter routing (llmEnabled = true, enableDirectFlag = false) was removed; pausing content filtering until direct flagging is configured"
                );
            }
        }
    }
    normalize_filter_preset_params(&mut cfg.filter);
    Ok((cfg, migration))
}

pub fn load_config(path: &Path) -> Result<AppConfig, CoreError> {
    Ok(load_config_with_migration(path)?.0)
}

pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let encoded = toml::to_string_pretty(config).map_err(|e| CoreError::Config(e.to_string()))?;
    fs::write(path, encoded)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use l4a_protocol::ClientFilterSourceMode;
    use tempfile::tempdir;

    #[test]
    fn load_config_pauses_legacy_llm_only_and_catalog_filter_profiles() {
        let dir = tempdir().unwrap();

        let llm_only = dir.path().join("llm_only.toml");
        fs::write(
            &llm_only,
            r#"
loadingDir = ""
workshopDir = ""

[filter]
enabled = true
mode = "local"
enableDirectFlag = false
llmEnabled = true
"#,
        )
        .unwrap();
        let (cfg, mig) = load_config_with_migration(&llm_only).unwrap();
        assert!(!cfg.filter.enabled);
        assert!(!cfg.filter.enable_direct_flag);
        assert!(mig.legacy_llm_only_routing);
        assert!(!mig.legacy_catalog_mode);

        let catalog_mode = dir.path().join("catalog.toml");
        fs::write(
            &catalog_mode,
            r#"
loadingDir = ""
workshopDir = ""

[filter]
enabled = true
mode = "catalog"
"#,
        )
        .unwrap();
        let (cfg, mig) = load_config_with_migration(&catalog_mode).unwrap();
        assert!(!cfg.filter.enabled);
        assert_eq!(cfg.filter.mode, ClientFilterSourceMode::Local);
        assert!(mig.legacy_catalog_mode);
        assert!(!mig.legacy_llm_only_routing);

        // Current local config with direct flagging enabled must remain untouched.
        let normal = dir.path().join("normal.toml");
        fs::write(
            &normal,
            r#"
loadingDir = ""
workshopDir = ""

[filter]
enabled = true
mode = "local"
enableDirectFlag = true
"#,
        )
        .unwrap();
        let (cfg, mig) = load_config_with_migration(&normal).unwrap();
        assert!(cfg.filter.enabled);
        assert!(!mig.any());
    }
}
