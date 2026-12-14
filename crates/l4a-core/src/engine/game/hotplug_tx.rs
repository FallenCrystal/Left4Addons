use super::addonlist::{
    addonlist_key_exists, reconcile_addonlist, resolve_addonlist_context, write_addonlist,
    AddonListUpdate,
};
use super::paths_and_locks::{
    check_active_custom_map_unload_conflict, expand_engine_path_aliases, is_enabled_vpk_path,
    is_sharing_violation, path_in_list, path_in_list_with_junctions, paths_eq, push_unique_path,
};
use super::{
    append_in_game_policy_warnings, has_active_map, hotplug_apply_options, policy_from_snapshot,
    ACTIVE_CUSTOM_MAP_UNLOAD, ADDONLIST_SYNC_FAILED, HOOK_TIMEOUT, HOTPLUG_MAP_CHANGED,
    HOTPLUG_SYNC_QUEUED, STARTUP_VPK_LOCKED,
};
use crate::engine::L4aEngine;
use crate::error::CoreError;
use crate::ops::addon_path;
use l4a_protocol::{
    head_mounted_vpks, AddonId, AddonSummary, AppConfig, CoreEvent, GameInstanceState,
    GameInstanceStatus, HookRuntimeSnapshot, HotplugApplyOptions, HotplugMapState,
    HotplugReloadHints, HotplugSyncReport, IssueId,
};
use l4a_vpk::{
    inspect_dummy_vpk, inspect_vpk_reload_hints, plan_in_game_vpk_mounts_with_policy,
    AddonListFile, DummyInspection,
};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Default)]
pub(in crate::engine) struct VpkMutationTarget {
    pub addon_ids: Vec<AddonId>,
    pub issue_targets: HashMap<IssueId, Vec<PathBuf>>,
    pub extra_paths: Vec<PathBuf>,
    pub include_workshop_dummies: bool,
    pub report_addon_conflicts: bool,
}

#[derive(Default)]
struct VpkUnmountTargets {
    paths: Vec<String>,
    addon_paths: Vec<(AddonId, Vec<String>)>,
}

impl VpkUnmountTargets {
    fn extend_from(&mut self, other: Self) {
        for path in other.paths {
            push_unique_path(&mut self.paths, path);
        }
        self.addon_paths.extend(other.addon_paths);
    }
}

#[derive(Clone)]
pub(super) struct UnmountedHeadVpk {
    path: String,
    content_hash: String,
    map: String,
    mode: String,
}

struct PreparedHotplugTx {
    original_session: Option<(u32, HookRuntimeSnapshot)>,
    unhooked_running: bool,
    pre_enabled_vpks: Vec<String>,
    pre_desired_vpks: Option<Vec<String>>,
    pre_unmounted_candidates: Vec<String>,
    pre_unmounted_head: Vec<UnmountedHeadVpk>,
    pre_hints: HotplugReloadHints,
    addons: HashMap<AddonId, AddonSummary>,
    batch_unmounts: HashMap<AddonId, Result<VpkUnmountTargets, CoreError>>,
    batch_issue_unmounts: HashMap<IssueId, Result<VpkUnmountTargets, CoreError>>,
    hook_unavailable: bool,
}

#[derive(PartialEq, Eq)]
struct HotplugDirectories {
    loading: PathBuf,
    workshop: PathBuf,
    addonlist: Option<PathBuf>,
}

impl From<&AppConfig> for HotplugDirectories {
    fn from(cfg: &AppConfig) -> Self {
        let resolve =
            |path: &str| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        Self {
            loading: resolve(&cfg.loading_dir),
            workshop: resolve(&cfg.workshop_dir),
            addonlist: resolve_addonlist_context(cfg, false).map(|(path, _)| path),
        }
    }
}

pub(in crate::engine) struct DeferredHotplug {
    directories: HotplugDirectories,
    // Some also requests persistence when the batch only disabled or removed files.
    activated: Option<Vec<String>>,
    pub(super) live: Option<DeferredLiveHotplug>,
    pub(super) next_retry_at: Option<Instant>,
    pub(super) backoff_secs: u64,
    paused_invalid_addonlist: Option<(PathBuf, u64, Option<SystemTime>)>,
}

const MAX_DEFERRED_HOTPLUG_BACKOFF_SECS: u64 = 30;

fn file_len_and_mtime(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn is_transient_hotplug_error(err: &CoreError) -> bool {
    match err {
        CoreError::Io(io_err) => matches!(
            io_err.kind(),
            io::ErrorKind::TimedOut
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::UnexpectedEof
                | io::ErrorKind::WouldBlock
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
        ),
        CoreError::Conflict(key) => {
            key == HOOK_TIMEOUT
                || key == "game.errors.hookNotReady"
                || key == HOTPLUG_MAP_CHANGED
                || key.starts_with(ACTIVE_CUSTOM_MAP_UNLOAD)
        }
        _ => false,
    }
}

pub(super) struct DeferredLiveHotplug {
    pub(super) pid: u32,
    pub(super) sync_hints: Option<HotplugReloadHints>,
    pub(super) restores: VecDeque<VpkRestore>,
}

impl DeferredLiveHotplug {
    pub(super) fn sync(pid: u32, hints: HotplugReloadHints) -> Self {
        Self {
            pid,
            sync_hints: Some(hints),
            restores: VecDeque::new(),
        }
    }
}

pub(super) struct VpkRestore {
    pub(super) paths: Vec<String>,
    pub(super) previous_head: Vec<UnmountedHeadVpk>,
    pub(super) previous_desired: Vec<String>,
    pub(super) previous_enabled: Vec<String>,
}

fn mounts_for_scope<'a>(
    previous_head: &[UnmountedHeadVpk],
    cfg: &AppConfig,
    snapshot: &'a HookRuntimeSnapshot,
) -> Cow<'a, [String]> {
    if !has_active_map(snapshot) || snapshot.addons_restricted_by_server() {
        return Cow::Borrowed(&snapshot.mounted_vpks);
    }

    let previously_active: Vec<_> = previous_head
        .iter()
        .filter(|saved| {
            snapshot.level_name_short.eq_ignore_ascii_case(&saved.map)
                && snapshot.game_mode.eq_ignore_ascii_case(&saved.mode)
                && real_vpk_content_hash(&saved.path).as_deref()
                    == Some(saved.content_hash.as_str())
        })
        .map(|saved| saved.path.clone())
        .collect();
    if previously_active.is_empty() {
        return Cow::Borrowed(&snapshot.mounted_vpks);
    }

    // An unchanged archive can retain the map or mode scope it had before the temporary unmount.
    let mut mounted = expand_engine_path_aliases(&previously_active, cfg, &snapshot.mod_dir);
    mounted.extend_from_slice(&snapshot.mounted_vpks);
    Cow::Owned(mounted)
}

fn real_vpk_content_hash(path: &str) -> Option<String> {
    match inspect_dummy_vpk(Path::new(path)) {
        DummyInspection::RealVpk { content_hash, .. } => Some(content_hash),
        _ => None,
    }
}

fn collect_enabled_path_targets<'a>(
    paths: &[PathBuf],
    addons: &'a HashMap<AddonId, AddonSummary>,
) -> (Vec<String>, Vec<(&'a AddonSummary, Vec<String>)>) {
    let mut candidates = Vec::new();
    let mut touched_addons = Vec::new();
    for path in paths {
        if is_enabled_vpk_path(path) {
            let path_str = path.to_string_lossy().into_owned();
            for addon in addons.values().filter(|addon| {
                addon
                    .current_path
                    .as_deref()
                    .is_some_and(|cp| paths_eq(cp, &path_str))
            }) {
                touched_addons.push((addon, vec![path_str.clone()]));
            }
            push_unique_path(&mut candidates, path_str);
        }
    }
    (candidates, touched_addons)
}

fn pause_on_invalid_addonlist(
    cfg: &AppConfig,
    pending: &mut DeferredHotplug,
    events: &dyn crate::engine::EventSink,
    phase: l4a_protocol::GameSessionPhase,
) {
    if let Some((addonlist_path, _)) = resolve_addonlist_context(cfg, true) {
        if let Some((len, mtime)) = file_len_and_mtime(&addonlist_path) {
            pending.paused_invalid_addonlist = Some((addonlist_path, len, mtime));
        }
    }
    events.emit(CoreEvent::AddonHotplugApplied {
        report: HotplugSyncReport {
            phase,
            warnings: vec![ADDONLIST_SYNC_FAILED.into()],
            ..Default::default()
        },
    });
}

impl L4aEngine {
    pub(super) fn defer_hotplug(
        &self,
        cfg: &AppConfig,
        live: Option<DeferredLiveHotplug>,
        activated: Option<Vec<String>>,
    ) {
        let directories = HotplugDirectories::from(cfg);
        let mut deferred = self.deferred_hotplug.lock().unwrap();
        if let Some(pending) = deferred
            .as_mut()
            .filter(|pending| pending.directories == directories)
        {
            pending.next_retry_at = None;
            pending.backoff_secs = 0;
            pending.paused_invalid_addonlist = None;
            if let Some(paths) = activated {
                let queued = pending.activated.get_or_insert_with(Vec::new);
                for path in paths {
                    push_unique_path(queued, path);
                }
            }
            if let Some(mut new) = live {
                if let Some(previous) = pending
                    .live
                    .as_mut()
                    .filter(|previous| previous.pid == new.pid)
                {
                    if let Some(hints) = new.sync_hints {
                        previous
                            .sync_hints
                            .get_or_insert_with(HotplugReloadHints::default)
                            .merge(&hints);
                    }
                    previous.restores.append(&mut new.restores);
                } else {
                    pending.live = Some(new);
                }
            }
        } else {
            *deferred = Some(DeferredHotplug {
                directories,
                activated,
                live,
                next_retry_at: None,
                backoff_secs: 0,
                paused_invalid_addonlist: None,
            });
        }
    }

    pub(crate) fn clear_deferred_hotplug(&self) {
        *self.deferred_hotplug.lock().unwrap() = None;
    }

    pub(in crate::engine) fn retry_deferred_hotplug(&self, status: &GameInstanceStatus) {
        {
            let guard = self.deferred_hotplug.lock().unwrap();
            let Some(pending) = guard.as_ref() else {
                return;
            };
            if let Some(until) = pending.next_retry_at {
                if Instant::now() < until {
                    return;
                }
            }
            if let Some((ref path, len, mtime)) = pending.paused_invalid_addonlist {
                if file_len_and_mtime(path) == Some((len, mtime)) {
                    return;
                }
            }
        }
        let Ok(_workspace) = self.lock_workspace() else {
            return;
        };
        let cfg = self.config();
        let Some(mut pending) = self.deferred_hotplug.lock().unwrap().take() else {
            return;
        };
        if !cfg.enable_hotplug || HotplugDirectories::from(&cfg) != pending.directories {
            return;
        }
        pending.paused_invalid_addonlist = None;

        let mut progress_made = false;
        let mut backoff_needed = false;

        if let Some(activated) = &pending.activated {
            let result = self
                .collect_ordered_vpk_inventory(&cfg, &[])
                .and_then(|inv| {
                    let paths: Vec<_> = inv
                        .enabled_disk
                        .into_iter()
                        .filter(|path| is_enabled_vpk_path(Path::new(path)))
                        .collect();
                    let real: Vec<_> = inv
                        .enabled_real
                        .into_iter()
                        .filter(|path| is_enabled_vpk_path(Path::new(path)))
                        .collect();
                    let dummies: Vec<_> = inv
                        .enabled_dummies
                        .into_iter()
                        .filter(|path| is_enabled_vpk_path(Path::new(path)))
                        .collect();
                    let priority_order = (!inv.saved_load_order.is_empty())
                        .then_some((real.as_slice(), dummies.as_slice()));
                    let mut desired = Vec::new();
                    reconcile_addonlist(
                        &cfg,
                        &paths,
                        activated,
                        &mut desired,
                        false,
                        priority_order,
                    )
                    .and_then(write_addonlist)
                    .map_err(CoreError::Io)
                });
            match result {
                Ok(()) => {
                    pending.activated = None;
                    progress_made = true;
                }
                Err(CoreError::Io(ref io_err)) if io_err.kind() == io::ErrorKind::InvalidData => {
                    tracing::warn!(error = %io_err, "Pausing deferred addonlist sync due to unreadable addonlist.txt");
                    pause_on_invalid_addonlist(
                        &cfg,
                        &mut pending,
                        self.events.as_ref(),
                        Default::default(),
                    );
                }
                Err(_) => {
                    backoff_needed = true;
                }
            }
        }

        pending.live = pending.live.filter(|live| status.pid == Some(live.pid));
        if pending.activated.is_none()
            && pending.paused_invalid_addonlist.is_none()
            && status.state == GameInstanceState::HookReady
        {
            if let Some(live) = pending.live.as_mut() {
                let pid = live.pid;
                if let Some(snapshot) = self
                    .game_manager
                    .bridge()
                    .query_attached(pid)
                    .filter(|snap| !snap.is_connected || has_active_map(snap))
                {
                    let result = if let Some(restore) = live.restores.front() {
                        self.restore_vpks(&cfg, pid, &snapshot, restore)
                    } else if let Some(hints) = live.sync_hints.as_ref() {
                        self.clone_game_sync_ctx()
                            .sync_attached(pid, &snapshot, false, hints)
                            .map(|_| ())
                    } else {
                        Ok(())
                    };
                    match result {
                        Ok(()) => {
                            if live.restores.pop_front().is_none() {
                                live.sync_hints = None;
                            }
                            progress_made = true;
                        }
                        Err(CoreError::Conflict(ref key)) if key == ADDONLIST_SYNC_FAILED => {
                            let is_invalid_addonlist = resolve_addonlist_context(&cfg, true)
                                .is_some_and(|(addonlist_path, addons_dir)| {
                                    AddonListFile::read_source_with_probe(&addonlist_path, |key| {
                                        addonlist_key_exists(key, &addons_dir, &cfg, None, true)
                                    })
                                    .is_err_and(|e| e.kind() == io::ErrorKind::InvalidData)
                                });
                            if is_invalid_addonlist {
                                pause_on_invalid_addonlist(
                                    &cfg,
                                    &mut pending,
                                    self.events.as_ref(),
                                    snapshot.session_phase(),
                                );
                            } else {
                                backoff_needed = true;
                            }
                        }
                        Err(CoreError::Conflict(ref key))
                            if key == HOTPLUG_MAP_CHANGED
                                || key.starts_with(ACTIVE_CUSTOM_MAP_UNLOAD) =>
                        {
                            // Wait cleanly for map transition without escalating retry backoff.
                        }
                        Err(ref err) if is_transient_hotplug_error(err) => {
                            tracing::warn!(pid, error = %err, "Transient error during deferred hotplug sync; keeping queued");
                            backoff_needed = true;
                        }
                        Err(err) => {
                            tracing::warn!(pid, error = %err, "Non-retryable deferred hotplug failure");
                            if live.restores.pop_front().is_none() {
                                live.sync_hints = None;
                            }
                        }
                    }
                }
            }
        }

        if progress_made {
            pending.backoff_secs = 0;
            pending.next_retry_at = None;
        } else if backoff_needed {
            pending.backoff_secs = if pending.backoff_secs == 0 {
                2
            } else {
                (pending.backoff_secs * 2).min(MAX_DEFERRED_HOTPLUG_BACKOFF_SECS)
            };
            pending.next_retry_at =
                Some(Instant::now() + Duration::from_secs(pending.backoff_secs));
        } else {
            pending.next_retry_at = None;
        }

        pending.live = pending
            .live
            .filter(|live| live.sync_hints.is_some() || !live.restores.is_empty());
        if pending.activated.is_some() || pending.live.is_some() {
            *self.deferred_hotplug.lock().unwrap() = Some(pending);
        }
    }

    pub(super) fn emit_hotplug_queued(&self, snapshot: &HookRuntimeSnapshot) {
        self.events.emit(CoreEvent::AddonHotplugApplied {
            report: HotplugSyncReport {
                phase: snapshot.session_phase(),
                warnings: vec![HOTPLUG_SYNC_QUEUED.into()],
                ..Default::default()
            },
        });
    }

    pub(super) fn handle_hotplug_apply_error(
        &self,
        cfg: &AppConfig,
        pid: u32,
        snap: &HookRuntimeSnapshot,
        hints: HotplugReloadHints,
        err: CoreError,
        context: &str,
    ) -> bool {
        match err {
            CoreError::Conflict(message) if message == HOTPLUG_MAP_CHANGED => {
                self.defer_hotplug(cfg, Some(DeferredLiveHotplug::sync(pid, hints)), None);
                self.emit_hotplug_queued(snap);
                true
            }
            err => {
                tracing::warn!(pid, error = %err, "{context}");
                let should_queue =
                    !matches!(err, CoreError::Unsupported(_) | CoreError::InvalidInput(_));
                if should_queue {
                    self.defer_hotplug(cfg, Some(DeferredLiveHotplug::sync(pid, hints)), None);
                    self.emit_hotplug_queued(snap);
                }
                let _ = self
                    .game_manager
                    .refresh_status_with_capture(cfg, || self.capture_startup_locked_set(cfg));
                should_queue
            }
        }
    }

    pub(in crate::engine) fn run_with_vpk_hotplug<T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mutate_fn: impl FnOnce() -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        self.run_with_vpk_hotplug_if(cfg, target, |_| mutate_fn(), |_| true)
    }

    pub(in crate::engine) fn run_with_vpk_hotplug_if<T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mutate_fn: impl FnOnce(
            &mut dyn FnMut(&AddonId) -> Result<(), CoreError>,
        ) -> Result<T, CoreError>,
        did_mutate: impl FnOnce(&T) -> bool,
    ) -> Result<T, CoreError> {
        self.run_with_vpk_hotplug_keyed(
            cfg,
            target,
            |prepared, id| prepared.batch_unmounts.remove(id),
            mutate_fn,
            did_mutate,
        )
    }

    pub(in crate::engine) fn run_with_vpk_hotplug_issues_if<T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mutate_fn: impl FnOnce(
            &mut dyn FnMut(&IssueId) -> Result<(), CoreError>,
        ) -> Result<T, CoreError>,
        did_mutate: impl FnOnce(&T) -> bool,
    ) -> Result<T, CoreError> {
        self.run_with_vpk_hotplug_keyed(
            cfg,
            target,
            |prepared, issue_id| prepared.batch_issue_unmounts.remove(issue_id),
            mutate_fn,
            did_mutate,
        )
    }

    fn run_with_vpk_hotplug_keyed<K, T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mut take_targets: impl FnMut(
            &mut PreparedHotplugTx,
            &K,
        ) -> Option<Result<VpkUnmountTargets, CoreError>>,
        mutate_fn: impl FnOnce(&mut dyn FnMut(&K) -> Result<(), CoreError>) -> Result<T, CoreError>,
        did_mutate: impl FnOnce(&T) -> bool,
    ) -> Result<T, CoreError> {
        self.suppress_watcher_for(Duration::from_secs(65));
        let mut prepared = match self.prepare_vpk_hotplug(cfg, &target) {
            Ok(p) => p,
            Err(err) => {
                self.suppress_watcher();
                return Err(err);
            }
        };
        let result = mutate_fn(&mut |key| {
            if let Some(targets) = take_targets(&mut prepared, key) {
                self.pre_unmount_vpks(cfg, &mut prepared, targets?)?;
            }
            Ok(())
        });

        match result {
            Ok(value) => {
                if did_mutate(&value) {
                    self.commit_vpk_hotplug(cfg, prepared);
                } else {
                    self.rollback_vpk_hotplug(cfg, &prepared);
                }
                self.suppress_watcher();
                Ok(value)
            }
            Err(err) => {
                self.rollback_vpk_hotplug(cfg, &prepared);
                self.suppress_watcher();
                if prepared.unhooked_running && is_sharing_violation(&err) {
                    return Err(CoreError::Conflict("game.errors.securedFileLocked".into()));
                }
                Err(err)
            }
        }
    }

    fn prepare_vpk_hotplug(
        &self,
        cfg: &AppConfig,
        target: &VpkMutationTarget,
    ) -> Result<PreparedHotplugTx, CoreError> {
        let pre_enabled_vpks = self.collect_enabled_real_vpks_ordered(cfg, &[])?;
        let addons: HashMap<AddonId, AddonSummary> = self
            .db
            .list_addons()?
            .into_iter()
            .map(|a| (a.id.clone(), a))
            .collect();

        let (active_session, unhooked_running) = self.probe_hotplug_session(
            cfg,
            true,
            "Failed to establish live game hook session before VPK mutation",
        );

        let no_addon_id = AddonId(String::new());
        let build_checked_targets = |candidate_paths: Vec<String>,
                                     touched_addons: &[(&AddonSummary, Vec<String>)]|
         -> Result<VpkUnmountTargets, CoreError> {
            if unhooked_running
                && (touched_addons.iter().any(|(addon, paths)| {
                    addon.enabled && self.game_manager.is_startup_locked(&addon.id, paths)
                }) || self
                    .game_manager
                    .is_startup_locked(&no_addon_id, &candidate_paths))
            {
                return Err(CoreError::Conflict(STARTUP_VPK_LOCKED.into()));
            }
            Ok(VpkUnmountTargets {
                paths: candidate_paths,
                addon_paths: touched_addons
                    .iter()
                    .map(|(addon, paths)| (addon.id.clone(), paths.clone()))
                    .collect(),
            })
        };

        let mut immediate_unmounts = VpkUnmountTargets::default();
        let mut batch_unmounts = HashMap::new();

        for id in &target.addon_ids {
            if let Some(addon) = addons.get(id) {
                let mut addon_paths = Vec::new();
                let mut addon_candidates = Vec::new();
                if let Ok(path) = addon_path(cfg, addon) {
                    let path_str = path.to_string_lossy().into_owned();
                    addon_paths.push(path_str.clone());
                    if is_enabled_vpk_path(path) {
                        addon_candidates.push(path_str);
                    }
                }
                if let Some(ref cp) = addon.current_path {
                    push_unique_path(&mut addon_paths, cp.clone());
                }
                if target.include_workshop_dummies {
                    if let Some(wid) = addon
                        .workshop_id
                        .filter(|_| !cfg.workshop_dir.trim().is_empty())
                    {
                        let ws_path = Path::new(&cfg.workshop_dir).join(format!("{wid}.vpk"));
                        let ws_str = ws_path.to_string_lossy().into_owned();
                        push_unique_path(&mut addon_paths, ws_str.clone());
                        if is_enabled_vpk_path(&ws_path) {
                            push_unique_path(&mut addon_candidates, ws_str);
                        }
                    }
                }
                let checked = build_checked_targets(addon_candidates, &[(addon, addon_paths)]);
                if target.report_addon_conflicts {
                    batch_unmounts.insert(id.clone(), checked);
                } else {
                    immediate_unmounts.extend_from(checked?);
                }
            }
        }

        let (extra_candidates, extra_touched) =
            collect_enabled_path_targets(&target.extra_paths, &addons);
        immediate_unmounts.extend_from(build_checked_targets(extra_candidates, &extra_touched)?);

        let mut batch_issue_unmounts = HashMap::new();
        for (issue_id, issue_paths) in &target.issue_targets {
            let (issue_candidates, touched_addons) =
                collect_enabled_path_targets(issue_paths, &addons);
            let checked = build_checked_targets(issue_candidates, &touched_addons);
            if target.report_addon_conflicts {
                batch_issue_unmounts.insert(issue_id.clone(), checked);
            } else {
                immediate_unmounts.extend_from(checked?);
            }
        }

        let mut prepared = PreparedHotplugTx {
            original_session: active_session,
            unhooked_running,
            pre_enabled_vpks,
            pre_desired_vpks: None,
            pre_unmounted_candidates: Vec::new(),
            pre_unmounted_head: Vec::new(),
            pre_hints: HotplugReloadHints::default(),
            addons,
            batch_unmounts,
            batch_issue_unmounts,
            hook_unavailable: false,
        };
        self.pre_unmount_vpks(cfg, &mut prepared, immediate_unmounts)?;
        Ok(prepared)
    }

    fn pre_unmount_vpks(
        &self,
        cfg: &AppConfig,
        prepared: &mut PreparedHotplugTx,
        targets: VpkUnmountTargets,
    ) -> Result<(), CoreError> {
        let paths = &targets.paths;
        let Some(pid) = prepared
            .original_session
            .as_ref()
            .filter(|_| !paths.is_empty())
            .map(|(pid, _)| *pid)
        else {
            return Ok(());
        };
        if prepared.hook_unavailable {
            return Err(CoreError::Conflict(HOOK_TIMEOUT.into()));
        }
        if prepared.pre_desired_vpks.is_none() {
            let mut desired = prepared.pre_enabled_vpks.clone();
            reconcile_addonlist(
                cfg,
                &prepared.pre_enabled_vpks,
                &[],
                &mut desired,
                false,
                None,
            )
            .map_err(|err| {
                tracing::warn!(pid, error = %err, "Failed to read addonlist.txt before VPK mutation");
                CoreError::Conflict(ADDONLIST_SYNC_FAILED.into())
            })?;
            prepared.pre_desired_vpks = Some(desired);
        }

        let _mutation_guard = self.game_manager.enter_mutation_rpc();
        let Some(snapshot) = self.game_manager.bridge().query_attached(pid) else {
            prepared.hook_unavailable = true;
            return Err(CoreError::Conflict(HOOK_TIMEOUT.into()));
        };
        if snapshot.is_connected {
            if !has_active_map(&snapshot) {
                return Err(CoreError::Conflict(HOTPLUG_MAP_CHANGED.into()));
            }
            let touched_addons: Vec<_> = targets
                .addon_paths
                .into_iter()
                .filter_map(|(id, paths)| prepared.addons.get(&id).map(|addon| (addon, paths)))
                .collect();
            let mut map_vpks = prepared.pre_enabled_vpks.clone();
            map_vpks.extend(head_mounted_vpks(&snapshot.mounted_vpks).iter().cloned());
            check_active_custom_map_unload_conflict(
                &snapshot.level_name_short,
                paths,
                &map_vpks,
                &prepared.addons,
                &touched_addons,
            )?;
        }

        let head_mounted = head_mounted_vpks(&snapshot.mounted_vpks);
        let mut pre_hints = Vec::new();
        let mut unmounted_head = Vec::new();
        for path in paths {
            let at_head = path_in_list_with_junctions(head_mounted, path, cfg, &snapshot.mod_dir);
            if !snapshot.is_connected || at_head {
                if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path)) {
                    pre_hints.push((path, hints));
                }
            }
            if snapshot.is_connected && at_head {
                if let Some(content_hash) = real_vpk_content_hash(path) {
                    unmounted_head.push(UnmountedHeadVpk {
                        path: path.clone(),
                        content_hash,
                        map: snapshot.level_name_short.clone(),
                        mode: snapshot.game_mode.clone(),
                    });
                }
            }
        }
        let unmount_requests = expand_engine_path_aliases(paths, cfg, &snapshot.mod_dir);
        let expected_map = HotplugMapState::from(&snapshot);
        match self
            .game_manager
            .bridge()
            .unmount_vpks(pid, &unmount_requests, &expected_map)
        {
            Ok((actually_unmounted, updated_snap)) => {
                let actual_aliases =
                    expand_engine_path_aliases(&actually_unmounted, cfg, &snapshot.mod_dir);
                for (path, hints) in pre_hints {
                    if path_in_list(&actual_aliases, path) {
                        prepared.pre_hints.merge(&hints);
                    }
                }
                prepared.pre_unmounted_head.extend(
                    unmounted_head
                        .into_iter()
                        .filter(|saved| path_in_list(&actual_aliases, &saved.path)),
                );
                for path in actually_unmounted {
                    push_unique_path(&mut prepared.pre_unmounted_candidates, path);
                }
                self.game_manager.update_from_snapshot(cfg, &updated_snap);
                Ok(())
            }
            Err(err) => {
                if !matches!(&err, CoreError::Conflict(message) if message == HOTPLUG_MAP_CHANGED) {
                    prepared.hook_unavailable = true;
                    tracing::warn!(pid, error = %err, "Deferring hotplug after a failed unmount");
                }
                match &err {
                    CoreError::Io(io_err) if io_err.kind() == io::ErrorKind::TimedOut => {
                        Err(CoreError::Conflict(HOOK_TIMEOUT.into()))
                    }
                    _ => Err(err),
                }
            }
        }
    }

    fn commit_vpk_hotplug(&self, cfg: &AppConfig, prepared: PreparedHotplugTx) {
        let active_pid = prepared.original_session.as_ref().map(|(pid, _)| *pid);
        let maybe_snap = active_pid
            .filter(|_| !prepared.hook_unavailable)
            .and_then(|pid| self.game_manager.snapshot_for_active_pid(pid));
        let fallback_snap = maybe_snap
            .as_ref()
            .or_else(|| prepared.original_session.as_ref().map(|(_, snap)| snap));
        let fallback_head = fallback_snap
            .map(|s| head_mounted_vpks(&s.mounted_vpks))
            .unwrap_or(&[]);

        let Ok(inv) = self.collect_ordered_vpk_inventory(cfg, fallback_head) else {
            return;
        };
        let has_custom_load_order = !inv.saved_load_order.is_empty();
        let post_enabled_vpks = inv.enabled_real;
        let all_enabled_disk_vpks = inv.enabled_disk;
        let dummy_vpks = inv.enabled_dummies;
        let mut desired_vpks = post_enabled_vpks.clone();

        let mut unmounted_vpks: Vec<String> = prepared
            .pre_enabled_vpks
            .iter()
            .filter(|pre| !path_in_list(&post_enabled_vpks, pre))
            .cloned()
            .collect();

        let unmounted_aliases = expand_engine_path_aliases(
            &prepared.pre_unmounted_candidates,
            cfg,
            fallback_snap
                .map(|snap| snap.mod_dir.as_str())
                .unwrap_or_default(),
        );
        let mount_candidates: Vec<String> = post_enabled_vpks
            .iter()
            .filter(|post| {
                !path_in_list(&prepared.pre_enabled_vpks, post)
                    || path_in_list(&unmounted_aliases, post)
            })
            .cloned()
            .collect();

        if unmounted_vpks.is_empty() && mount_candidates.is_empty() {
            return;
        }

        let activated_vpks: Vec<_> = mount_candidates
            .iter()
            .filter(|path| !path_in_list(&prepared.pre_enabled_vpks, path))
            .cloned()
            .collect();
        let priority_order =
            has_custom_load_order.then_some((post_enabled_vpks.as_slice(), dummy_vpks.as_slice()));
        if (cfg.enable_hotplug || has_custom_load_order) && !prepared.unhooked_running {
            if let Err(err) = reconcile_addonlist(
                cfg,
                &all_enabled_disk_vpks,
                &activated_vpks,
                &mut desired_vpks,
                active_pid.is_none() && !has_custom_load_order,
                priority_order,
            )
            .and_then(write_addonlist)
            {
                tracing::warn!(error = %err, "Deferring addonlist.txt sync after VPK mutation");
                if cfg.enable_hotplug {
                    self.defer_hotplug(
                        cfg,
                        active_pid
                            .filter(|_| !prepared.hook_unavailable)
                            .map(|pid| DeferredLiveHotplug::sync(pid, prepared.pre_hints.clone())),
                        Some(activated_vpks),
                    );
                    self.rollback_vpk_hotplug(cfg, &prepared);
                }
                self.events.emit(CoreEvent::AddonHotplugApplied {
                    report: HotplugSyncReport {
                        phase: fallback_snap
                            .map(|snap| snap.session_phase())
                            .unwrap_or_default(),
                        warnings: vec![ADDONLIST_SYNC_FAILED.into()],
                        ..Default::default()
                    },
                });
                return;
            }
        }

        if prepared.hook_unavailable {
            if let Some(pid) = active_pid {
                self.defer_hotplug(
                    cfg,
                    Some(DeferredLiveHotplug::sync(pid, prepared.pre_hints)),
                    None,
                );
            }
            self.events.emit(CoreEvent::AddonHotplugApplied {
                report: HotplugSyncReport {
                    warnings: vec!["game.errors.hookNotReady".into()],
                    ..Default::default()
                },
            });
            return;
        }

        if let (Some(pid), Some(snap)) = (active_pid, maybe_snap.as_ref()) {
            let mounted_vpks: Vec<_> = mount_candidates
                .iter()
                .filter(|path| path_in_list(&desired_vpks, path))
                .cloned()
                .collect();
            let mut effective_mounts = mounted_vpks.clone();
            let mut deferred_selective_vpks = Vec::new();
            let mut deferred_restricted_vpks = Vec::new();
            let mut evicted_restricted_vpks = Vec::new();

            if snap.is_connected {
                let scope_mounted = expand_engine_path_aliases(
                    &mounts_for_scope(&prepared.pre_unmounted_head, cfg, snap),
                    cfg,
                    &snap.mod_dir,
                );
                let plan = plan_in_game_vpk_mounts_with_policy(
                    &mounted_vpks,
                    &post_enabled_vpks,
                    &scope_mounted,
                    &snap.level_name_short,
                    false,
                    policy_from_snapshot(snap),
                );
                for restricted in &plan.restricted_mounted_vpks {
                    push_unique_path(&mut unmounted_vpks, restricted.clone());
                }
                effective_mounts = plan.mount_vpks;
                deferred_selective_vpks = plan.deferred_selective_vpks;
                deferred_restricted_vpks = plan.deferred_server_restricted_vpks;
                evicted_restricted_vpks = plan.restricted_mounted_vpks;
            }
            unmounted_vpks = expand_engine_path_aliases(&unmounted_vpks, cfg, &snap.mod_dir);

            let mut merged_hints = prepared.pre_hints.clone();
            for path_str in &effective_mounts {
                if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path_str)) {
                    merged_hints.merge(&hints);
                }
            }
            for path_str in &evicted_restricted_vpks {
                if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path_str)) {
                    merged_hints.merge(&hints);
                }
            }

            let options = HotplugApplyOptions {
                pre_unmount_applied: prepared.pre_hints != HotplugReloadHints::default(),
                ..hotplug_apply_options(
                    cfg,
                    snap,
                    &unmounted_vpks,
                    &mount_candidates,
                    &desired_vpks,
                    &post_enabled_vpks,
                )
            };
            let _mutation_guard = self.game_manager.enter_mutation_rpc();
            match self.game_manager.bridge().apply_hotplug(
                pid,
                &unmounted_vpks,
                &effective_mounts,
                &desired_vpks,
                &merged_hints,
                &options,
            ) {
                Ok((mut report, updated_snap)) => {
                    append_in_game_policy_warnings(
                        &mut report.warnings,
                        snap,
                        !deferred_restricted_vpks.is_empty() || !evicted_restricted_vpks.is_empty(),
                        !deferred_selective_vpks.is_empty(),
                    );
                    self.game_manager.update_from_snapshot(cfg, &updated_snap);
                    self.events.emit(CoreEvent::AddonHotplugApplied { report });
                }
                Err(err) => {
                    self.handle_hotplug_apply_error(
                        cfg,
                        pid,
                        snap,
                        prepared.pre_hints,
                        err,
                        "Failed to apply post-mutation VPK hotplug",
                    );
                }
            }
        }
    }

    fn rollback_vpk_hotplug(&self, cfg: &AppConfig, prepared: &PreparedHotplugTx) {
        if prepared.hook_unavailable {
            return;
        }
        let (Some((pid, original)), Some(pre_desired)) = (
            prepared.original_session.as_ref(),
            prepared.pre_desired_vpks.as_ref(),
        ) else {
            return;
        };
        if prepared.pre_unmounted_candidates.is_empty() {
            return;
        }
        let latest = self.game_manager.snapshot_for_active_pid(*pid);
        let snap = latest.as_ref().unwrap_or(original);
        let restore = VpkRestore {
            paths: prepared.pre_unmounted_candidates.clone(),
            previous_head: prepared.pre_unmounted_head.clone(),
            previous_desired: pre_desired.clone(),
            previous_enabled: prepared.pre_enabled_vpks.clone(),
        };
        match self.restore_vpks(cfg, *pid, snap, &restore) {
            Err(ref err) if is_transient_hotplug_error(err) => {
                self.defer_hotplug(
                    cfg,
                    Some(DeferredLiveHotplug {
                        pid: *pid,
                        sync_hints: None,
                        restores: VecDeque::from([restore]),
                    }),
                    None,
                );
                self.emit_hotplug_queued(snap);
            }
            Err(err) => {
                tracing::warn!(pid, error = %err, "Failed to restore temporarily unmounted VPKs")
            }
            Ok(()) => {}
        }
    }

    fn restore_vpks(
        &self,
        cfg: &AppConfig,
        pid: u32,
        snap: &HookRuntimeSnapshot,
        restore: &VpkRestore,
    ) -> Result<(), CoreError> {
        if snap.is_connected && !has_active_map(snap) {
            return Err(CoreError::Conflict(HOTPLUG_MAP_CHANGED.into()));
        }
        let on_disk: Vec<String> = self
            .collect_enabled_real_vpks_ordered(cfg, head_mounted_vpks(&snap.mounted_vpks))
            .unwrap_or_else(|_| restore.previous_enabled.clone())
            .into_iter()
            .filter(|path| is_enabled_vpk_path(Path::new(path)))
            .collect();
        let mut desired = on_disk.clone();
        let current_addonlist = reconcile_addonlist(cfg, &on_disk, &[], &mut desired, false, None);
        if !matches!(
            current_addonlist,
            Ok(Some(AddonListUpdate {
                original: Some(_),
                ..
            }))
        ) {
            desired.retain(|path| path_in_list(&restore.previous_desired, path));
        }
        let mut still_on_disk: Vec<String> = restore
            .paths
            .iter()
            .filter(|p| {
                path_in_list_with_junctions(&desired, p, cfg, &snap.mod_dir)
                    && is_enabled_vpk_path(Path::new(p))
            })
            .cloned()
            .collect();
        if snap.is_connected {
            let scope_mounted = expand_engine_path_aliases(
                &mounts_for_scope(&restore.previous_head, cfg, snap),
                cfg,
                &snap.mod_dir,
            );
            still_on_disk = plan_in_game_vpk_mounts_with_policy(
                &still_on_disk,
                &on_disk,
                &scope_mounted,
                &snap.level_name_short,
                false,
                policy_from_snapshot(snap),
            )
            .mount_vpks;
        }
        if still_on_disk.is_empty() && desired == restore.previous_desired {
            return Ok(());
        }
        let mut hints = HotplugReloadHints::default();
        for path in &still_on_disk {
            if let Ok(mounted_hints) = inspect_vpk_reload_hints(Path::new(path)) {
                hints.merge(&mounted_hints);
            }
        }
        let options = HotplugApplyOptions {
            temporary_restore: true,
            ..hotplug_apply_options(cfg, snap, &[], &restore.paths, &desired, &on_disk)
        };
        let _mutation_guard = self.game_manager.enter_mutation_rpc();
        let (_, snap) = self.game_manager.bridge().apply_hotplug(
            pid,
            &[],
            &still_on_disk,
            &desired,
            &hints,
            &options,
        )?;
        self.game_manager.update_from_snapshot(cfg, &snap);
        Ok(())
    }
}
