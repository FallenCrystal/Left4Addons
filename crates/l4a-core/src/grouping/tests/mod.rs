mod campaign_matching;
mod folders;
mod partitioning_invariants;

use crate::db::LocalDb;
use chrono::Utc;
use l4a_protocol::{
    AddonDirType, AddonId, AddonSummary, BundleRecord, InstallState, MapEntry, MetadataSource,
    WorkshopDependency, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use std::collections::BTreeMap;
use std::ops::Deref;

pub(super) const CAMP: &[&str] = &["Campaign"];
pub(super) const CAMP_MAP: &[&str] = &["Campaign", "Map"];
pub(super) const NONE: &[&str] = &[];
pub(super) const CREATOR_1: &str = "76561198000000001";

fn opt_str(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

pub(super) fn ids(raw: &[&str]) -> Vec<AddonId> {
    raw.iter().map(|s| AddonId((*s).into())).collect()
}

pub(super) fn assert_bundle(bundles: &[BundleRecord], name: &str, expected: &[&str]) {
    let b = bundles
        .iter()
        .find(|b| b.name == name)
        .unwrap_or_else(|| panic!("missing bundle {name}: {bundles:?}"));
    assert_eq!(b.member_addon_ids, ids(expected));
}

pub(super) fn make_addon(
    id: &str,
    wid: Option<u64>,
    file_name: &str,
    addon_title: Option<&str>,
    author: Option<&str>,
    categories: &[&str],
    map_codes: &[&str],
) -> AddonSummary {
    let mut info = BTreeMap::new();
    if let Some(t) = addon_title {
        info.insert("addontitle".into(), t.into());
    }
    if let Some(a) = author {
        info.insert("addonauthor".into(), a.into());
    }
    AddonSummary {
        id: AddonId(id.into()),
        workshop_id: wid.and_then(|w| WorkshopId::new(w).ok()),
        title: addon_title
            .map(str::to_string)
            .unwrap_or_else(|| file_name.trim_end_matches(".vpk").to_string()),
        addon_title: addon_title.map(str::to_string),
        workshop_title: None,
        author: author.map(str::to_string),
        version: Some("1.0".into()),
        install_state: InstallState::Installed,
        primary_dir: Some(AddonDirType::Loading),
        enabled: true,
        current_file_name: Some(file_name.into()),
        current_path: Some(format!("/addons/{file_name}")),
        content_hash: Some(format!("hash_{id}")),
        file_size: 1024,
        files_count: 10,
        cover_image: None,
        local_cover_image: None,
        categories: categories.iter().map(|c| (*c).to_string()).collect(),
        content_tags: Vec::new(),
        maps: map_codes
            .iter()
            .map(|c| MapEntry {
                code: (*c).into(),
                name: (*c).into(),
                image_path: None,
                image_hint: None,
            })
            .collect(),
        dependencies: Vec::new(),
        has_dummy_bypass: false,
        remote_status: WorkshopItemStatus::Unknown,
        local_time_updated: None,
        remote_time_updated: None,
        update_available: false,
        addon_info: info,
    }
}

pub(super) fn make_ws_snapshot(
    wid: u64,
    title: &str,
    creator_id: &str,
    tags: &[&str],
    deps: &[u64],
) -> WorkshopItemRecord {
    WorkshopItemRecord {
        workshop_id: WorkshopId::new(wid).unwrap(),
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: title.into(),
        description: Some("Campaign multi-part workshop item description".into()),
        creator_steam_id: Some(creator_id.into()),
        creator_name: Some(format!("Creator_{creator_id}")),
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: Some(2048),
        time_created: Some(1_700_000_000),
        time_updated: Some(1_700_000_100),
        tags: tags.iter().map(|t| (*t).to_string()).collect(),
        dependencies: deps
            .iter()
            .map(|d| WorkshopDependency {
                workshop_id: WorkshopId::new(*d).unwrap(),
                title: None,
                required: true,
            })
            .collect(),
        collection_children: Vec::new(),
        subscriptions: None,
        favorites: None,
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    }
}

pub(super) struct TestDb(pub LocalDb);

impl Deref for TestDb {
    type Target = LocalDb;
    fn deref(&self) -> &LocalDb {
        &self.0
    }
}

impl TestDb {
    pub(super) fn new() -> Self {
        Self(LocalDb::open_in_memory().unwrap())
    }

    pub(super) fn ws(
        &self,
        wid: u64,
        file: &str,
        title: &str,
        author: &str,
        cats: &[&str],
        maps: &[&str],
    ) {
        let a = make_addon(
            &format!("ws:{wid}"),
            Some(wid),
            file,
            opt_str(title),
            opt_str(author),
            cats,
            maps,
        );
        self.0.upsert_addon(&a).unwrap();
    }

    pub(super) fn ws1(
        &self,
        wid: u64,
        file: &str,
        title: &str,
        author: &str,
        cat: &str,
        map: &str,
    ) {
        let cats: &[&str] = if cat.is_empty() { NONE } else { &[cat] };
        let maps: &[&str] = if map.is_empty() { NONE } else { &[map] };
        self.ws(wid, file, title, author, cats, maps);
    }

    pub(super) fn ws_part(&self, wid: u64, file: &str, title: &str, author: &str) {
        self.ws(wid, file, title, author, NONE, NONE);
    }

    pub(super) fn ws_camp(&self, wid: u64, file: &str, title: &str, author: &str, map: &str) {
        self.ws(wid, file, title, author, CAMP_MAP, &[map]);
    }

    pub(super) fn part(&self, id: &str, file: &str, title: &str, author: &str) {
        self.local(id, file, title, author, NONE, NONE);
    }

    pub(super) fn camp(&self, id: &str, file: &str, title: &str, author: &str, map: &str) {
        self.local(id, file, title, author, CAMP_MAP, &[map]);
    }

    pub(super) fn desc_part(&self, id: &str, file: &str, title: &str, author: &str, desc: &str) {
        self.local_desc(id, file, title, author, desc, NONE, NONE);
    }

    pub(super) fn desc_camp(
        &self,
        id: &str,
        file: &str,
        title: &str,
        author: &str,
        desc: &str,
        maps: &[&str],
    ) {
        self.local_desc(id, file, title, author, desc, CAMP, maps);
    }

    pub(super) fn local(
        &self,
        id: &str,
        file: &str,
        title: &str,
        author: &str,
        cats: &[&str],
        maps: &[&str],
    ) {
        self.local_ver(id, file, title, author, Some("1.0"), cats, maps);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn local_ver(
        &self,
        id: &str,
        file: &str,
        title: &str,
        author: &str,
        version: Option<&str>,
        cats: &[&str],
        maps: &[&str],
    ) {
        let mut a = make_addon(id, None, file, opt_str(title), opt_str(author), cats, maps);
        a.version = version.map(str::to_string);
        self.0.upsert_addon(&a).unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn local_desc(
        &self,
        id: &str,
        file: &str,
        title: &str,
        author: &str,
        desc: &str,
        cats: &[&str],
        maps: &[&str],
    ) {
        let mut a = make_addon(id, None, file, opt_str(title), opt_str(author), cats, maps);
        a.addon_info.insert("addondescription".into(), desc.into());
        self.0.upsert_addon(&a).unwrap();
    }

    pub(super) fn snap(
        &self,
        wid: u64,
        title: &str,
        creator_id: &str,
        tags: &[&str],
        deps: &[u64],
    ) {
        self.0
            .upsert_workshop_snapshot(&make_ws_snapshot(wid, title, creator_id, tags, deps), true)
            .unwrap();
    }

    pub(super) fn snap1(&self, wid: u64, title: &str, creator_id: &str, tag: &str, deps: &[u64]) {
        let tags: &[&str] = if tag.is_empty() { NONE } else { &[tag] };
        self.snap(wid, title, creator_id, tags, deps);
    }

    pub(super) fn snap0(&self, wid: u64, title: &str, creator_id: &str) {
        self.snap(wid, title, creator_id, NONE, &[]);
    }

    pub(super) fn snap_creator(
        &self,
        wid: u64,
        title: &str,
        creator_id: &str,
        creator_name: &str,
        tags: &[&str],
        deps: &[u64],
    ) {
        let mut snap = make_ws_snapshot(wid, title, creator_id, tags, deps);
        snap.creator_name = Some(creator_name.into());
        self.0.upsert_workshop_snapshot(&snap, true).unwrap();
    }
}
