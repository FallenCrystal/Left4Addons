pub use super::RecordedEvents;

use super::write_vpk_entries;
use l4a_core::game::mock::{MockGameHookBridge, MockHookCall};
use l4a_core::game::DiscoveredGameProcess;
use l4a_core::L4aEngine;
use l4a_protocol::{
    AddonBatchReport, AddonId, AppConfig, CoreEvent, DashboardSnapshot, HotplugApplyOptions,
    HotplugReloadHints, HotplugSyncReport, LoadPriorityApplyReport, LoadoutProfile, ProfileId,
    WorkshopId,
};
use l4a_vpk::{generate_dummy_vpk, write_vpk, AddonListFile, DummySpec, VpkFileToWrite};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tempfile::{tempdir, TempDir};

pub fn write_custom_vpk(
    path: &Path,
    title: &str,
    map_code: Option<&str>,
    include_material: bool,
    include_sound: bool,
    include_model: bool,
) {
    let campaign_flag = if map_code.is_some() { "1" } else { "0" };
    let addoninfo = format!(
        "\"AddonInfo\"\n{{\n    \"addonSteamAppID\" \"550\"\n    \"addonversion\" \"1.0\"\n    \"addontitle\" \"{title}\"\n    \"addonauthor\" \"Tester\"\n    \"addonContent_Campaign\" \"{campaign_flag}\"\n}}\n"
    );
    let mut entries = vec![VpkFileToWrite {
        ext: "txt".into(),
        path: "".into(),
        filename: "addoninfo".into(),
        content: addoninfo.into_bytes(),
    }];
    if let Some(code) = map_code {
        let mission = format!(
            "\"mission\"\n{{\n    \"Name\" \"{code}\"\n    \"modes\"\n    {{\n        \"coop\"\n        {{\n            \"1\" {{ \"Map\" \"{code}\" \"DisplayName\" \"{title}\" }}\n        }}\n    }}\n}}\n"
        );
        entries.push(VpkFileToWrite {
            ext: "txt".into(),
            path: "missions".into(),
            filename: code.into(),
            content: mission.into_bytes(),
        });
        entries.push(VpkFileToWrite {
            ext: "bsp".into(),
            path: "maps".into(),
            filename: code.into(),
            content: b"FAKE_BSP".to_vec(),
        });
    }
    if include_material {
        entries.push(VpkFileToWrite {
            ext: "vmt".into(),
            path: "materials/models/weapons".into(),
            filename: "skin".into(),
            content: b"VertexLitGeneric {}".to_vec(),
        });
    }
    if include_sound {
        entries.push(VpkFileToWrite {
            ext: "wav".into(),
            path: "sound/weapons".into(),
            filename: "shot".into(),
            content: b"RIFF....WAVE".to_vec(),
        });
    }
    if include_model {
        entries.push(VpkFileToWrite {
            ext: "mdl".into(),
            path: "models/weapons".into(),
            filename: "v_rifle".into(),
            content: b"IDST0".to_vec(),
        });
    }
    write_vpk(path, &entries).unwrap();
}

pub fn setup_fake_game_layout_with_hotplug(
    root: &Path,
    enable_hotplug: bool,
) -> (PathBuf, PathBuf, AppConfig) {
    let game_root = root.join("Left 4 Dead 2");
    let mod_dir = game_root.join("left4dead2");
    let loading_dir = mod_dir.join("addons");
    let workshop_dir = loading_dir.join("workshop");
    fs::create_dir_all(&workshop_dir).unwrap();
    let exe_path = game_root.join("left4dead2.exe");
    fs::write(&exe_path, b"MZ_FAKE_L4D2").unwrap();
    fs::write(mod_dir.join("addonlist.txt"), "\"AddonList\"\n{\n}\n").unwrap();

    let cfg = AppConfig {
        loading_dir: loading_dir.to_string_lossy().into_owned(),
        workshop_dir: workshop_dir.to_string_lossy().into_owned(),
        enable_hotplug,
        enable_live_hotplug: enable_hotplug,
        ..Default::default()
    };
    (exe_path, mod_dir, cfg)
}

pub fn setup_fake_game_layout(root: &Path) -> (PathBuf, PathBuf, AppConfig) {
    setup_fake_game_layout_with_hotplug(root, true)
}

pub fn make_engine_with_hook(
    root: &Path,
    config: AppConfig,
    hook_bridge: Arc<MockGameHookBridge>,
    events: Arc<RecordedEvents>,
) -> L4aEngine {
    super::make_engine_inner(
        root,
        config,
        Arc::new(l4a_core::steam::MockSteamBridge::new(false)),
        Some(hook_bridge),
        events,
    )
}

pub async fn wait_for_hotplug(condition: impl Fn() -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !condition() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

pub struct HotplugTestEnv {
    pub root: TempDir,
    pub exe: PathBuf,
    pub mod_dir: PathBuf,
    pub loading_dir: PathBuf,
    pub workshop_dir: PathBuf,
    pub addonlist_path: PathBuf,
    pub hook: Arc<MockGameHookBridge>,
    pub events: Arc<RecordedEvents>,
    pub cfg: AppConfig,
    engine: OnceLock<Arc<L4aEngine>>,
}

impl HotplugTestEnv {
    pub fn new() -> Self {
        Self::with_hotplug(true)
    }

    pub fn with_hotplug(enable_hotplug: bool) -> Self {
        let root = tempdir().unwrap();
        let (exe, mod_dir, cfg) = setup_fake_game_layout_with_hotplug(root.path(), enable_hotplug);
        let loading_dir = PathBuf::from(&cfg.loading_dir);
        let workshop_dir = PathBuf::from(&cfg.workshop_dir);
        let addonlist_path = mod_dir.join("addonlist.txt");
        Self {
            root,
            exe,
            mod_dir,
            loading_dir,
            workshop_dir,
            addonlist_path,
            hook: Arc::new(MockGameHookBridge::new()),
            events: Arc::new(RecordedEvents::default()),
            cfg,
            engine: OnceLock::new(),
        }
    }

    pub fn with_cfg(mut self, f: impl FnOnce(&mut AppConfig)) -> Self {
        f(&mut self.cfg);
        self
    }

    pub fn with_locks(self) -> Self {
        self.hook.set_hold_real_os_locks(true);
        self
    }

    pub fn exe_str(&self) -> String {
        self.exe.to_string_lossy().into_owned()
    }

    pub fn insecure(&self, pid: u32) -> &Self {
        self.hook
            .set_process(DiscoveredGameProcess::InsecureInstance {
                pid,
                exe_path: Some(self.exe_str()),
                engine_ready: true,
            });
        self
    }

    pub fn secured(&self, pid: u32) -> &Self {
        self.hook
            .set_process(DiscoveredGameProcess::SecuredInstance {
                pid,
                exe_path: Some(self.exe_str()),
            });
        self
    }

    pub fn offline(&self) -> &Self {
        self.hook.set_process(DiscoveredGameProcess::NotRunning);
        self
    }

    pub fn in_game(&self, connected: bool, map: &str) -> &Self {
        self.hook.set_in_game_map(true, connected, map);
        self
    }

    pub fn main_menu(&self) -> &Self {
        self.hook.set_in_game_map(false, false, "");
        self
    }

    pub fn server_policy(&self, sv_pure: u8, vanilla: bool, mode: &str) -> &Self {
        self.hook.set_server_policy(sv_pure, vanilla, mode);
        self
    }

    pub fn loading(&self, name: &str) -> PathBuf {
        self.loading_dir.join(name)
    }

    pub fn workshop(&self, name: &str) -> PathBuf {
        self.workshop_dir.join(name)
    }

    pub fn skin(&self, name: &str, title: &str) -> PathBuf {
        self.skin_flags(name, title, true, false, false)
    }

    pub fn skin_flags(&self, name: &str, title: &str, mat: bool, snd: bool, mdl: bool) -> PathBuf {
        let path = self.loading(name);
        write_custom_vpk(&path, title, None, mat, snd, mdl);
        path
    }

    pub fn campaign(&self, name: &str, title: &str, map: &str) -> PathBuf {
        self.campaign_flags(name, title, map, true, false, false)
    }

    pub fn campaign_flags(
        &self,
        name: &str,
        title: &str,
        map: &str,
        mat: bool,
        snd: bool,
        mdl: bool,
    ) -> PathBuf {
        let path = self.loading(name);
        write_custom_vpk(&path, title, Some(map), mat, snd, mdl);
        path
    }

    pub fn mode_pack(&self, name: &str) -> PathBuf {
        let path = self.loading(name);
        write_vpk_entries(
            &path,
            &[
                (
                    "addoninfo.txt",
                    br#""AddonInfo" { "addontitle" "Mode Pack" }"#,
                ),
                ("modes/hotplug_test_mode.txt", b"\"hotplug_test_mode\" {}"),
            ],
        );
        path
    }

    pub fn pak01(&self) -> PathBuf {
        let path = self.mod_dir.join("pak01_dir.vpk");
        fs::write(&path, b"VANILLA").unwrap();
        path
    }

    pub fn dummy_pair(
        &self,
        wid: u64,
        loading_name: &str,
        title: &str,
        map: Option<&str>,
        [mat, snd, mdl]: [bool; 3],
    ) -> (PathBuf, PathBuf) {
        let loading_vpk = self.loading(loading_name);
        let workshop_vpk = self.workshop(&format!("{wid}.vpk"));
        write_custom_vpk(&loading_vpk, title, map, mat, snd, mdl);
        generate_dummy_vpk(
            &loading_vpk,
            &workshop_vpk,
            &DummySpec {
                workshop_id: WorkshopId(wid),
                original_hash: l4a_vpk::extract_addon_metadata(&loading_vpk, self.root.path())
                    .content_hash,
                original_size: fs::metadata(&loading_vpk).unwrap().len(),
                original_time_updated: None,
            },
        )
        .unwrap();
        (loading_vpk, workshop_vpk)
    }

    pub fn write_addonlist(&self, entries: &[(&str, bool)]) {
        let mut out = String::from("\"AddonList\"\n{\n");
        for (name, enabled) in entries {
            let flag = if *enabled { "1" } else { "0" };
            let _ = writeln!(out, "\t\"{name}\"\t\t\"{flag}\"");
        }
        out.push_str("}\n");
        fs::write(&self.addonlist_path, out).unwrap();
    }

    pub fn read_addonlist(&self) -> AddonListFile {
        AddonListFile::read(&self.addonlist_path).unwrap()
    }

    pub fn mount_all(&self, paths: &[&Path]) {
        let strs: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        self.hook.mount_and_lock_vpks(&strs);
    }

    pub fn mount_tail(&self, paths: &[&Path]) {
        let strs: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        self.hook.mount_tail_and_lock_vpks(&strs);
    }

    pub fn engine(&self) -> &Arc<L4aEngine> {
        self.engine.get_or_init(|| {
            Arc::new(make_engine_with_hook(
                self.root.path(),
                self.cfg.clone(),
                self.hook.clone(),
                self.events.clone(),
            ))
        })
    }

    pub fn scan(&self) -> DashboardSnapshot {
        self.engine().scan().unwrap()
    }

    pub fn snap(&self) -> DashboardSnapshot {
        self.engine().snapshot().unwrap()
    }

    pub fn id_by_title(&self, title: &str) -> AddonId {
        self.snap()
            .addons
            .into_iter()
            .find(|a| a.title == title)
            .unwrap_or_else(|| panic!("missing addon {title}"))
            .id
    }

    pub fn id_by_file(&self, file: &str) -> AddonId {
        self.snap()
            .addons
            .into_iter()
            .find(|a| a.current_file_name.as_deref() == Some(file))
            .unwrap_or_else(|| panic!("missing addon {file}"))
            .id
    }

    pub fn id_by_wid(&self, wid: u64) -> AddonId {
        self.snap()
            .addons
            .into_iter()
            .find(|a| a.workshop_id == Some(WorkshopId(wid)))
            .unwrap_or_else(|| panic!("missing workshop addon {wid}"))
            .id
    }

    pub fn toggle(&self, ids: &[AddonId], enabled: bool) -> AddonBatchReport {
        self.engine().toggle_addons(ids, enabled, false).unwrap()
    }

    pub fn toggle_one(&self, id: &AddonId, enabled: bool) -> AddonBatchReport {
        self.toggle(std::slice::from_ref(id), enabled)
    }

    pub fn rename(&self, id: &AddonId, new_name: &str) -> AddonBatchReport {
        self.engine()
            .apply_renames(&[(id.clone(), new_name.into())])
            .unwrap()
    }

    pub fn save_profile(
        &self,
        id: &str,
        name: &str,
        enabled_addon_ids: Vec<AddonId>,
    ) -> LoadoutProfile {
        self.engine()
            .save_profile(LoadoutProfile {
                id: ProfileId::new(id).unwrap(),
                name: name.into(),
                description: String::new(),
                enabled_addon_ids,
            })
            .unwrap()
    }

    pub fn status(&self) -> l4a_protocol::GameInstanceStatus {
        self.engine().get_game_instance_status()
    }

    pub fn save_cfg(&self, f: impl FnOnce(&mut AppConfig)) -> AppConfig {
        let mut cfg = self.engine().config();
        f(&mut cfg);
        self.engine().save_config(cfg).unwrap()
    }

    pub fn set_order(&self, ids: &[AddonId]) -> LoadPriorityApplyReport {
        self.engine().set_addon_load_order(ids).unwrap()
    }

    pub fn addonlist_entries(&self) -> Vec<(String, bool)> {
        self.read_addonlist().entries
    }

    pub async fn sync(&self, force: bool) -> HotplugSyncReport {
        self.engine().sync_game_hotplug(force).await.unwrap()
    }

    pub fn resolve(
        &self,
        id: &l4a_protocol::IssueId,
        action: l4a_protocol::ReconcileAction,
    ) -> DashboardSnapshot {
        self.engine().resolve_issue(id, action).unwrap()
    }

    pub fn del(&self, id: &AddonId, files: bool, purge: bool) -> AddonBatchReport {
        self.engine()
            .delete_addons(std::slice::from_ref(id), files, purge)
            .unwrap()
    }

    pub fn is_mounted(&self, suffix: &str) -> bool {
        self.hook
            .snapshot()
            .mounted_vpks
            .iter()
            .any(|p| p.ends_with(suffix))
    }

    pub fn mounted(&self) -> Vec<String> {
        self.hook.snapshot().mounted_vpks
    }

    pub fn has_apply_call(
        &self,
        pred: impl Fn(
            &[String],
            &[String],
            &[String],
            &HotplugReloadHints,
            &HotplugApplyOptions,
        ) -> bool,
    ) -> bool {
        self.hook.calls().iter().any(|c| match c {
            MockHookCall::ApplyHotplug {
                unmount_vpks,
                mount_vpks,
                desired_enabled_addon_vpks,
                hints,
                options,
                ..
            } => pred(
                unmount_vpks,
                mount_vpks,
                desired_enabled_addon_vpks,
                hints,
                options,
            ),
            _ => false,
        })
    }

    pub fn has_unmount_call(&self, suffix: &str) -> bool {
        self.hook.calls().iter().any(|c| match c {
            MockHookCall::UnmountVpks { paths, .. } => paths.iter().any(|p| p.ends_with(suffix)),
            _ => false,
        })
    }

    pub fn hotplug_reports(&self) -> Vec<HotplugSyncReport> {
        self.events
            .drain()
            .into_iter()
            .filter_map(|ev| match ev {
                CoreEvent::AddonHotplugApplied { report } => Some(report),
                _ => None,
            })
            .collect()
    }
}
