use super::filter::sanitize_filter_config;
use super::workshop::build_resolver_from_config;
use super::L4aEngine;
use crate::config::save_config;
use crate::error::CoreError;
use l4a_protocol::{AppConfig, CoreEvent};
use std::io;
use std::path::Path;
use std::sync::Arc;

impl L4aEngine {
    fn apply_saved_config(&self, mut next: AppConfig) -> Result<(AppConfig, bool), CoreError> {
        let workspace = self.lock_workspace()?;
        if next.workshop_dir.is_empty() && !next.loading_dir.is_empty() {
            next.workshop_dir = Path::new(&next.loading_dir)
                .join("workshop")
                .to_string_lossy()
                .into_owned();
        }
        next.download_concurrency = next.download_concurrency.clamp(1, 8);
        sanitize_filter_config(&mut next.filter)?;
        crate::ops::normalize_rename_rules(&mut next.rename_rules);
        crate::ops::validate_rename_rules(&next.rename_rules)?;
        save_config(&self.paths.settings_path, &next)?;
        let filter_cache = self.filter_cache.lock().unwrap();
        let (
            dirs_changed,
            filter_worker_changed,
            game_cfg_changed,
            should_detach_hook,
            should_enable_hotplug,
        ) = {
            let mut guard = self.config.write().unwrap();
            self.mirror.set_https_only(next.https_only);
            let changed =
                guard.loading_dir != next.loading_dir || guard.workshop_dir != next.workshop_dir;
            let worker_changed = guard.filter.local_command != next.filter.local_command
                || guard.filter.local_working_dir != next.filter.local_working_dir
                || (guard.filter.enabled && !next.filter.enabled);
            let detach_hook = (guard.enable_hotplug && !next.enable_hotplug)
                || (next.enable_hotplug && guard.enable_live_hotplug && !next.enable_live_hotplug);
            let enable_hotplug = next.enable_hotplug
                && (!guard.enable_hotplug
                    || (!guard.enable_live_hotplug && next.enable_live_hotplug));
            let game_changed = changed
                || guard.game_exe_path != next.game_exe_path
                || guard.game_launch_args != next.game_launch_args
                || guard.inherit_steam_launch_args != next.inherit_steam_launch_args
                || guard.enable_hotplug != next.enable_hotplug
                || guard.enable_live_hotplug != next.enable_live_hotplug;
            *guard = next.clone();
            (
                changed,
                worker_changed,
                game_changed,
                detach_hook,
                enable_hotplug,
            )
        };
        self.local_filter.set_launch_config(
            &next.filter.local_command,
            next.filter.local_working_dir.as_deref(),
        );

        let active_policy_sig = self.current_filter_policy_signature(&next);
        if let Err(err) = self.db.prune_filter_verdicts_except(&active_policy_sig) {
            tracing::warn!(error = %err, "Failed to clear stale filter verdict cache while saving config");
        }
        drop(filter_cache);

        if let Some(ref dyn_bridge) = self.dynamic_bridge {
            dyn_bridge.set_enabled(!next.disable_steamworks_sdk);
        }
        let new_resolver =
            build_resolver_from_config(&next, self.mirror.clone(), self.steam_bridge.clone());
        *self.resolver.write().unwrap() = new_resolver;
        self.download_gate.set_limit(next.download_concurrency);
        self.hydration_backoff.lock().unwrap().clear();

        let watch_error = if dirs_changed {
            let callback = self.watcher_rescan_cb.lock().unwrap().clone();
            callback.and_then(|cb| self.start_watcher(cb).err())
        } else {
            None
        };
        drop(workspace);
        if should_detach_hook {
            if let Err(err) = self
                .game_manager
                .detach_manual_with_capture(&next, || self.capture_startup_locked_set(&next))
            {
                tracing::warn!(error = %err, "Failed to detach game hook when disabling hotplug");
            }
            self.clear_deferred_hotplug();
        } else if should_enable_hotplug {
            let _ = self
                .game_manager
                .on_hotplug_settings_enabled(&next, || self.capture_startup_locked_set(&next));
        } else if game_cfg_changed {
            let _ = self
                .game_manager
                .refresh_status_with_capture(&next, || self.capture_startup_locked_set(&next));
        }
        if let Some(err) = watch_error {
            self.events.emit(CoreEvent::WatchError {
                message: format!("Failed to rebind addon directory watcher: {err}"),
            });
        }
        Ok((next, filter_worker_changed))
    }

    pub fn save_config(&self, next: AppConfig) -> Result<AppConfig, CoreError> {
        let (saved, filter_worker_changed) = self.apply_saved_config(next)?;
        if filter_worker_changed {
            let keep_running = saved.filter.enabled;
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let lf = self.local_filter.clone();
                handle.spawn(async move {
                    lf.stop_if_launch_mismatched(keep_running).await;
                });
            }
        }
        Ok(saved)
    }

    pub async fn save_config_async(&self, next: AppConfig) -> Result<AppConfig, CoreError> {
        let (saved, filter_worker_changed) = self.apply_saved_config(next)?;
        if filter_worker_changed {
            let keep_running = saved.filter.enabled;
            self.local_filter
                .stop_if_launch_mismatched(keep_running)
                .await;
        }
        Ok(saved)
    }

    pub async fn save_config_nonblocking(
        self: &Arc<Self>,
        next: AppConfig,
    ) -> Result<AppConfig, CoreError> {
        let engine = Arc::clone(self);
        let (saved, filter_worker_changed) =
            tokio::task::spawn_blocking(move || engine.apply_saved_config(next))
                .await
                .map_err(|err| CoreError::Io(io::Error::other(err)))??;
        if filter_worker_changed {
            let keep_running = saved.filter.enabled;
            self.local_filter
                .stop_if_launch_mismatched(keep_running)
                .await;
        }
        Ok(saved)
    }
}
