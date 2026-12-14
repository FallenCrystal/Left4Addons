pub mod auth;
pub mod config;
mod credentials;
pub mod db;
mod mcp;
pub mod routes;
pub mod search;
pub mod search_service;
mod singleflight;
pub mod sync;
pub mod upstream;
pub mod web_assets;

#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

// Bound jemalloc to 2 arenas, release unused virtual mappings to the kernel,
// and decay dirty/muzzy pages back to the kernel after bursty queries or sync ticks.
#[cfg(target_os = "linux")]
#[allow(non_upper_case_globals)]
#[used]
#[export_name = "malloc_conf"]
pub static malloc_conf: Option<&'static libc::c_char> = Some(unsafe {
    &*c"narenas:2,retain:false,dirty_decay_ms:5000,muzzy_decay_ms:5000,tcache_max:4096".as_ptr()
});

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn mallctl(
        name: *const std::ffi::c_char,
        oldp: *mut std::ffi::c_void,
        oldlenp: *mut usize,
        newp: *mut std::ffi::c_void,
        newlen: usize,
    ) -> std::ffi::c_int;
}

#[cfg(target_os = "linux")]
pub(crate) fn purge_allocator_pages() {
    // Flush the current thread's tcache and purge unused pages across all arenas
    // (`MALLCTL_ARENAS_ALL == 4096`) after heavy one-off operations like SQLite migration.
    unsafe {
        let _ = mallctl(
            c"thread.tcache.flush".as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        );
        let _ = mallctl(
            c"arena.4096.purge".as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        );
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn purge_allocator_pages() {}

pub(crate) fn empty_item_record(
    workshop_id: l4a_protocol::WorkshopId,
    status: l4a_protocol::WorkshopItemStatus,
    title: impl Into<String>,
    source: l4a_protocol::MetadataSource,
    fetched_at: chrono::DateTime<chrono::Utc>,
) -> l4a_protocol::WorkshopItemRecord {
    l4a_protocol::WorkshopItemRecord {
        workshop_id,
        file_type: l4a_protocol::WorkshopFileType::Item,
        status,
        title: title.into(),
        description: None,
        creator_steam_id: None,
        creator_name: None,
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: None,
        time_created: None,
        time_updated: None,
        tags: Vec::new(),
        dependencies: Vec::new(),
        collection_children: Vec::new(),
        subscriptions: None,
        favorites: None,
        source,
        fetched_at,
    }
}

#[cfg(test)]
pub(crate) fn test_sample_item(
    id: u64,
    status: l4a_protocol::WorkshopItemStatus,
    title: impl Into<String>,
) -> l4a_protocol::WorkshopItemRecord {
    l4a_protocol::WorkshopItemRecord {
        time_created: Some(1_700_000_000),
        time_updated: Some(1_700_000_100),
        subscriptions: Some(100),
        ..empty_item_record(
            l4a_protocol::WorkshopId(id),
            status,
            title,
            l4a_protocol::MetadataSource::SteamKit,
            chrono::Utc::now(),
        )
    }
}

use auth::AdminAuthManager;
use config::{CatalogConfig, CatalogConfigStore};
use db::ServerRepo;
use mcp::McpService;
use search_service::CatalogSearchService;
use std::sync::Arc;
use sync::CatalogSyncCoordinator;
use upstream::{MockWorkshopUpstream, WorkshopUpstream};

#[derive(Clone)]
pub struct ServerState {
    pub config_store: Arc<CatalogConfigStore>,
    pub repo: Arc<ServerRepo>,
    pub auth: Arc<AdminAuthManager>,
    pub upstream: Arc<dyn WorkshopUpstream>,
    pub sync: Arc<CatalogSyncCoordinator>,
    pub search: Arc<CatalogSearchService>,
    pub mcp: Arc<McpService>,
}

impl ServerState {
    pub fn with_components(
        config_store: Arc<CatalogConfigStore>,
        repo: Arc<ServerRepo>,
        upstream: Arc<dyn WorkshopUpstream>,
    ) -> Self {
        let cfg = config_store.get();
        let auth = Arc::new(AdminAuthManager::new(
            cfg.admin.username,
            cfg.admin.password,
            cfg.admin.session_ttl_hours,
        ));
        Self::with_components_and_auth(config_store, repo, auth, upstream)
    }

    pub fn with_components_and_auth(
        config_store: Arc<CatalogConfigStore>,
        repo: Arc<ServerRepo>,
        auth: Arc<AdminAuthManager>,
        upstream: Arc<dyn WorkshopUpstream>,
    ) -> Self {
        let sync =
            CatalogSyncCoordinator::new(config_store.clone(), repo.clone(), upstream.clone());
        let search = Arc::new(CatalogSearchService::new(
            config_store.clone(),
            repo.clone(),
            upstream.clone(),
        ));
        let mcp = McpService::new(config_store.clone(), search.clone());
        Self {
            config_store,
            repo,
            auth,
            upstream,
            sync,
            search,
            mcp,
        }
    }

    pub fn in_memory(admin_password: impl Into<String>) -> anyhow::Result<Self> {
        Self::in_memory_with_upstream(admin_password, Arc::new(MockWorkshopUpstream::new()))
    }

    pub fn in_memory_with_upstream(
        admin_password: impl Into<String>,
        upstream: Arc<dyn WorkshopUpstream>,
    ) -> anyhow::Result<Self> {
        let mut cfg = CatalogConfig::default();
        cfg.admin.password = admin_password.into();
        let store = Arc::new(CatalogConfigStore::new(None, cfg));
        let repo = Arc::new(ServerRepo::open_in_memory()?);
        Ok(Self::with_components(store, repo, upstream))
    }
}

pub use routes::{build_bootstrap_router, BootstrapRouterHandle};

pub fn build_router(state: ServerState) -> axum::Router {
    routes::router(state)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{mallctl, malloc_conf};
    use std::ffi::{c_void, CStr};

    unsafe fn read_mallctl<T: Copy + Default>(name: &CStr) -> T {
        let mut val = T::default();
        let mut len = std::mem::size_of::<T>();
        let rc = unsafe {
            mallctl(
                name.as_ptr(),
                (&raw mut val).cast::<c_void>(),
                &raw mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(rc, 0, "mallctl({name:?}) failed with rc={rc}");
        assert_eq!(len, std::mem::size_of::<T>());
        val
    }

    #[test]
    fn jemalloc_malloc_conf_matches_c_pointer_abi_and_applies_tuning() {
        assert_eq!(
            std::mem::size_of_val(&malloc_conf),
            std::mem::size_of::<*const libc::c_char>()
        );
        let raw_ptr = malloc_conf.expect("malloc_conf must be non-null") as *const libc::c_char;
        let conf_str = unsafe { CStr::from_ptr(raw_ptr) }.to_str().unwrap();
        assert!(conf_str.contains("narenas:2"));

        if std::env::var_os("MALLOC_CONF").is_none()
            && !std::path::Path::new("/etc/malloc.conf").exists()
        {
            unsafe {
                let narenas: u32 = read_mallctl(c"opt.narenas");
                let retain: bool = read_mallctl(c"opt.retain");
                let dirty_decay_ms: isize = read_mallctl(c"opt.dirty_decay_ms");
                let muzzy_decay_ms: isize = read_mallctl(c"opt.muzzy_decay_ms");
                let tcache_max: usize = read_mallctl(c"opt.tcache_max");

                assert_eq!(narenas, 2);
                assert!(!retain);
                assert_eq!(dirty_decay_ms, 5000);
                assert_eq!(muzzy_decay_ms, 5000);
                assert_eq!(tcache_max, 4096);
            }
        }
    }
}
