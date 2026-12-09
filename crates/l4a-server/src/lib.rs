pub mod auth;
pub mod config;
mod credentials;
pub mod db;
pub mod filter;
pub mod hybrid_search;
#[path = "../../filter-assets/image_prep.rs"]
mod image_prep;
mod mcp;
pub mod routes;
pub mod search;
pub mod sync;
pub mod upstream;
pub mod web_assets;

pub use image_prep::init_filter_image_worker;

#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

// Bound jemalloc to 2 arenas, release virtual mappings for the RLIMIT_AS WebP worker,
// and decay dirty/muzzy pages back to the kernel after bursty queries or sync ticks.
#[cfg(target_os = "linux")]
#[allow(non_upper_case_globals)]
#[used]
#[export_name = "malloc_conf"]
pub static malloc_conf: Option<&'static libc::c_char> = Some(unsafe {
    &*c"narenas:2,retain:false,dirty_decay_ms:5000,muzzy_decay_ms:5000,tcache_max:4096".as_ptr()
});

#[cfg(target_os = "linux")]
pub(crate) fn purge_allocator_pages() {
    use std::ffi::{c_char, c_int, c_void};

    unsafe extern "C" {
        fn mallctl(
            name: *const c_char,
            oldp: *mut c_void,
            oldlenp: *mut usize,
            newp: *mut c_void,
            newlen: usize,
        ) -> c_int;
    }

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

use auth::AdminAuthManager;
use config::{CatalogConfig, CatalogConfigStore};
use db::ServerRepo;
use filter::CatalogFilterService;
use hybrid_search::HybridSearchService;
use mcp::McpService;
use std::path::Path;
use std::sync::Arc;
use sync::CatalogSyncCoordinator;
use upstream::{MockWorkshopUpstream, SteamCmClient, WorkshopUpstream};

#[derive(Clone)]
pub struct ServerState {
    pub config_store: Arc<CatalogConfigStore>,
    pub repo: Arc<ServerRepo>,
    pub auth: Arc<AdminAuthManager>,
    pub upstream: Arc<dyn WorkshopUpstream>,
    pub sync: Arc<CatalogSyncCoordinator>,
    pub search: Arc<HybridSearchService>,
    pub filter: Arc<CatalogFilterService>,
    pub mcp: Arc<McpService>,
}

impl ServerState {
    pub fn from_config_store(config_store: Arc<CatalogConfigStore>) -> anyhow::Result<Self> {
        let db_path = config_store.get().server.db_path;
        Self::from_config_store_with_db_path(config_store, &db_path)
    }

    pub fn from_config_store_with_db_path(
        config_store: Arc<CatalogConfigStore>,
        db_path: &Path,
    ) -> anyhow::Result<Self> {
        let pool_size = config_store.get().server.db_read_pool_size;
        let repo = Arc::new(ServerRepo::open_with_pool_size(db_path, pool_size)?);
        let upstream: Arc<dyn WorkshopUpstream> =
            Arc::new(SteamCmClient::new(config_store.clone()));
        Ok(Self::with_components(config_store, repo, upstream))
    }

    pub fn open_config_file(config_path: &Path) -> anyhow::Result<(Self, bool)> {
        let (cfg, created) = CatalogConfig::load_or_init(config_path)?;
        let store = Arc::new(CatalogConfigStore::new(
            Some(config_path.to_path_buf()),
            cfg,
        ));
        let state = Self::from_config_store(store)?;
        Ok((state, created))
    }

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
        let search = Arc::new(HybridSearchService::new(
            config_store.clone(),
            repo.clone(),
            upstream.clone(),
        ));
        let filter = CatalogFilterService::new(config_store.clone(), repo.clone());
        let mcp = McpService::new(config_store.clone(), search.clone(), filter.clone());
        Self {
            config_store,
            repo,
            auth,
            upstream,
            sync,
            search,
            filter,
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
    use super::malloc_conf;
    use std::ffi::{c_char, c_int, c_void, CStr};

    unsafe extern "C" {
        fn mallctl(
            name: *const c_char,
            oldp: *mut c_void,
            oldlenp: *mut usize,
            newp: *mut c_void,
            newlen: usize,
        ) -> c_int;
    }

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
