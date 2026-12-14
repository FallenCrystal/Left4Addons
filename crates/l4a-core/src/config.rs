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
}

impl AppPaths {
    pub fn from_runtime_dir(runtime_dir: impl AsRef<Path>) -> Self {
        let root = runtime_dir.as_ref().to_path_buf();
        let hooks_dir = root.join("hooks");
        let config_dir = root.join("config");
        let cache_dir = root.join("cache");
        Self {
            runtime_dir: root,
            hooks_dir,
            settings_path: config_dir.join("settings.toml"),
            mirrors_path: config_dir.join("mirrors.json"),
            db_path: cache_dir.parent().unwrap().join("l4a_v2.db"),
            image_cache_dir: cache_dir.join("images"),
            download_cache_dir: cache_dir.join("downloading"),
            hook_cache_dir: cache_dir.join("hook"),
            config_dir,
            cache_dir,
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
        Ok(())
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StartupConfigMigration {
    pub(crate) legacy_catalog_mode: bool,
    pub(crate) legacy_llm_only_routing: bool,
    pub(crate) legacy_local_deployment: bool,
    pub(crate) rename_utf8_limit_normalized: bool,
}

impl StartupConfigMigration {
    pub(crate) fn any(self) -> bool {
        self.legacy_catalog_mode
            || self.legacy_llm_only_routing
            || self.legacy_local_deployment
            || self.rename_utf8_limit_normalized
    }
}

pub(crate) fn load_config_with_migration(
    path: &Path,
) -> Result<(AppConfig, StartupConfigMigration), CoreError> {
    if !path.exists() {
        return Ok((AppConfig::default(), StartupConfigMigration::default()));
    }
    let content = fs::read_to_string(path)?;
    let mut cfg =
        toml::from_str::<AppConfig>(&content).map_err(|e| CoreError::Config(e.to_string()))?;
    let mut migration = StartupConfigMigration::default();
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
            let legacy_git_deploy = filter_tbl.contains_key("repoUrl")
                || filter_tbl.contains_key("localParams")
                || filter_tbl.contains_key("trackLatest")
                || filter_tbl.contains_key("pinnedCommit")
                || filter_tbl.contains_key("preset");

            let has_top_level_max_images =
                filter_tbl.contains_key("maxImages") || filter_tbl.contains_key("max_images");
            if !has_top_level_max_images {
                if let Some(legacy_max) = filter_tbl
                    .get("localParams")
                    .and_then(toml::Value::as_table)
                    .and_then(|lp| lp.get("maxImages").or_else(|| lp.get("max_images")))
                    .and_then(toml::Value::as_integer)
                {
                    if let Ok(parsed) = u32::try_from(legacy_max.max(1)) {
                        cfg.filter.max_images = parsed;
                    }
                }
            }

            if was_enabled && legacy_catalog {
                cfg.filter.enabled = false;
                migration.legacy_catalog_mode = true;
                tracing::warn!(
                    "Legacy filter mode = \"catalog\" was removed; pausing content filtering until a local --stdio command is configured"
                );
            }
            if was_enabled && legacy_llm_enabled && !cfg.filter.enable_direct_flag {
                cfg.filter.enabled = false;
                migration.legacy_llm_only_routing = true;
                tracing::warn!(
                    "Legacy LLM-only filter routing (llmEnabled = true, enableDirectFlag = false) was removed; pausing content filtering until direct flagging is configured"
                );
            }
            if was_enabled
                && !legacy_catalog
                && (legacy_git_deploy || cfg.filter.local_command.trim().is_empty())
                && cfg.filter.local_command.trim().is_empty()
            {
                cfg.filter.enabled = false;
                migration.legacy_local_deployment = true;
                tracing::warn!(
                    "Local content filter now launches via a configured --stdio command; pausing content filtering until localCommand is configured"
                );
            }
        }
    }
    cfg.filter.max_images = cfg.filter.max_images.clamp(1, 8);
    let prev_measure_utf8 = cfg.rename_rules.measure_utf8_path_limit;
    crate::ops::normalize_rename_rules(&mut cfg.rename_rules);
    migration.rename_utf8_limit_normalized =
        prev_measure_utf8 != cfg.rename_rules.measure_utf8_path_limit;
    Ok((cfg, migration))
}

pub fn load_config(path: &Path) -> Result<AppConfig, CoreError> {
    Ok(load_config_with_migration(path)?.0)
}

pub(crate) fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    use std::io::Write;

    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => {
            fs::create_dir_all(p)?;
            p
        }
        _ => Path::new("."),
    };
    let mut tmp = tempfile::Builder::new()
        .prefix(".l4a-")
        .tempfile_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), CoreError> {
    let encoded = toml::to_string_pretty(config).map_err(|e| CoreError::Config(e.to_string()))?;
    atomic_write_bytes(path, encoded.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn load_config_pauses_legacy_llm_only_catalog_and_git_deploy_profiles() {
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
localCommand = "python l4filter.py --stdio"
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
        assert!(!mig.legacy_local_deployment);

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
        assert!(mig.legacy_catalog_mode);

        let legacy_deploy = dir.path().join("legacy_deploy.toml");
        fs::write(
            &legacy_deploy,
            r#"
loadingDir = ""
workshopDir = ""

[filter]
enabled = true
mode = "local"
preset = "strict"
trackLatest = false
pinnedCommit = "abc1234"

[filter.localParams]
maxImages = 5
"#,
        )
        .unwrap();
        let (cfg, mig) = load_config_with_migration(&legacy_deploy).unwrap();
        assert!(!cfg.filter.enabled);
        assert!(mig.legacy_local_deployment);
        assert_eq!(cfg.filter.max_images, 5);

        let minimal_legacy_local = dir.path().join("minimal_legacy_local.toml");
        fs::write(
            &minimal_legacy_local,
            r#"
loadingDir = ""
workshopDir = ""

[filter]
enabled = true
mode = "local"
"#,
        )
        .unwrap();
        let (cfg, mig) = load_config_with_migration(&minimal_legacy_local).unwrap();
        assert!(!cfg.filter.enabled);
        assert!(mig.legacy_local_deployment);

        // Current local config with a stdio command must remain untouched.
        let normal = dir.path().join("normal.toml");
        fs::write(
            &normal,
            r#"
loadingDir = ""
workshopDir = ""

[filter]
enabled = true
mode = "local"
localCommand = "python deploy/l4filter.py --stdio"
enableDirectFlag = true
"#,
        )
        .unwrap();
        let (cfg, mig) = load_config_with_migration(&normal).unwrap();
        assert!(cfg.filter.enabled);
        assert!(!mig.any());
    }

    #[test]
    fn save_config_writes_atomically_and_creates_parent_dirs() {
        let dir = tempdir().unwrap();
        let nested = dir.path().join("nested/config/settings.toml");

        let mut cfg = AppConfig {
            loading_dir: "/tmp/loading".into(),
            ..Default::default()
        };
        save_config(&nested, &cfg).unwrap();
        assert_eq!(load_config(&nested).unwrap().loading_dir, "/tmp/loading");

        cfg.loading_dir = "/tmp/loading2".into();
        save_config(&nested, &cfg).unwrap();
        assert_eq!(load_config(&nested).unwrap().loading_dir, "/tmp/loading2");

        let leftover_temps = fs::read_dir(nested.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".l4a-"))
            .count();
        assert_eq!(leftover_temps, 0);
    }
}
