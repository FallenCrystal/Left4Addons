use super::{BridgeError, SteamCapabilities};
use libloading::Library;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

type InitFn = unsafe extern "C" fn() -> *mut c_char;
type RequestFn = unsafe extern "C" fn(*const c_char) -> *mut c_char;
type FreeStringFn = unsafe extern "C" fn(*mut c_char);
type ShutdownFn = unsafe extern "C" fn();

pub(super) struct BridgeApi {
    // 声明顺序决定 Drop 顺序：先卸载 bridge 主库，再卸载支撑运行库（如 libsteam_api）。
    _library: Library,
    _dependencies: Vec<Library>,
    init: InitFn,
    request_json: RequestFn,
    free_string: FreeStringFn,
    shutdown: ShutdownFn,
    call_gate: Mutex<()>,
    shutdown_called: AtomicBool,
}

impl BridgeApi {
    fn shutdown_once(&self) {
        let _gate = self.call_gate.lock();
        if !self.shutdown_called.swap(true, Ordering::SeqCst) {
            unsafe {
                (self.shutdown)();
            }
        }
    }
}

impl Drop for BridgeApi {
    fn drop(&mut self) {
        self.shutdown_once();
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RawInitResponse {
    ok: bool,
    version: Option<String>,
    error: Option<String>,
    current_user_steam_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RawRequest {
    method: String,
    payload: Value,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RawResponse {
    ok: bool,
    payload: Value,
    error: Option<String>,
}

struct LoadedBridge {
    api: Arc<BridgeApi>,
    capabilities: SteamCapabilities,
}

pub(super) struct DynamicBridgeState {
    hooks_dirs: Vec<PathBuf>,
    enabled: Mutex<bool>,
    inner: Mutex<Option<LoadedBridge>>,
    last_error: Mutex<Option<String>>,
}

impl DynamicBridgeState {
    pub(super) fn new(hooks_dirs: Vec<PathBuf>, enabled: bool) -> Self {
        Self {
            hooks_dirs,
            enabled: Mutex::new(enabled),
            inner: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        if let Ok(mut flag) = self.enabled.lock() {
            *flag = enabled;
        }
        if !enabled {
            self.unload_sync();
        }
    }

    pub(super) fn unload_sync(&self) {
        let loaded = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            guard.take()
        };
        if let Some(loaded) = loaded {
            loaded.api.shutdown_once();
            drop(loaded);
        }
    }

    pub(super) fn ensure_loaded(&self) -> Result<(Arc<BridgeApi>, SteamCapabilities), BridgeError> {
        let enabled = self.enabled.lock().map(|g| *g).unwrap_or(false);
        if !enabled {
            return Err(BridgeError::Unavailable(
                "配置中已禁用 Steamworks SDK".into(),
            ));
        }

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| BridgeError::Unavailable("Steam bridge 状态锁异常".into()))?;
        if let Some(ref loaded) = *guard {
            return Ok((loaded.api.clone(), loaded.capabilities.clone()));
        }

        let lib_path = match resolve_bridge_library_path(&self.hooks_dirs) {
            Ok(path) => path,
            Err(expected) => {
                let msg = format!("未找到 Steam bridge 库: {}", expected.display());
                if let Ok(mut err) = self.last_error.lock() {
                    *err = Some(msg.clone());
                }
                return Err(BridgeError::Unavailable(msg));
            }
        };

        match unsafe { load_bridge_api(&lib_path) } {
            Ok((api, caps)) => {
                tracing::info!(target: "l4a::steam", library = %lib_path.display(), capabilities = ?caps, "Loaded Steam bridge library");
                let api = Arc::new(api);
                *guard = Some(LoadedBridge {
                    api: api.clone(),
                    capabilities: caps.clone(),
                });
                if let Ok(mut err) = self.last_error.lock() {
                    *err = None;
                }
                Ok((api, caps))
            }
            Err(msg) => {
                tracing::warn!(target: "l4a::steam", library = %lib_path.display(), error = %msg, "Failed to load Steam bridge library");
                if let Ok(mut err) = self.last_error.lock() {
                    *err = Some(msg.clone());
                }
                Err(BridgeError::Unavailable(msg))
            }
        }
    }

    pub(super) fn call_sync(&self, method: &str, payload: Value) -> Result<Value, BridgeError> {
        let started = std::time::Instant::now();
        let result = self.call_sync_inner(method, payload);
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match &result {
            // Download progress is polled; keep it out of INFO.
            Ok(_) if method.contains("status") => {
                tracing::debug!(target: "l4a::steam", method, elapsed_ms, "Steamworks call completed")
            }
            Ok(_) => {
                tracing::info!(target: "l4a::steam", method, elapsed_ms, "Steamworks call completed")
            }
            Err(err) => {
                tracing::warn!(target: "l4a::steam", method, elapsed_ms, error = %err, "Steamworks call failed")
            }
        }
        result
    }

    fn call_sync_inner(&self, method: &str, payload: Value) -> Result<Value, BridgeError> {
        let (api, _) = self.ensure_loaded()?;
        let req = serde_json::to_string(&RawRequest {
            method: method.to_string(),
            payload,
        })
        .map_err(|e| BridgeError::Serialization(e.to_string()))?;

        let raw = invoke_raw_string(&api, Some(&req)).map_err(BridgeError::CallFailed)?;
        let resp: RawResponse =
            serde_json::from_str(&raw).map_err(|e| BridgeError::Serialization(e.to_string()))?;
        if resp.ok {
            Ok(resp.payload)
        } else {
            Err(BridgeError::CallFailed(
                resp.error.unwrap_or_else(|| format!("调用 {method} 失败")),
            ))
        }
    }
}

pub(super) fn default_hooks_dir(base_dir: &Path) -> PathBuf {
    base_dir.join("l4a").join("hooks")
}

pub(super) fn bridge_library_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "l4a-steam-bridge.dll"
    } else if cfg!(target_os = "macos") {
        "libl4a-steam-bridge.dylib"
    } else {
        "libl4a-steam-bridge.so"
    }
}

pub(super) fn resolve_bridge_library_path(hooks_dirs: &[PathBuf]) -> Result<PathBuf, PathBuf> {
    let name = bridge_library_name();
    for dir in hooks_dirs {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Ok(std::path::absolute(&candidate).unwrap_or(candidate));
        }
    }
    let expected = hooks_dirs
        .first()
        .map(|dir| dir.join(name))
        .unwrap_or_else(|| PathBuf::from("l4a").join("hooks").join(name));
    Err(expected)
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn steam_api_library_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "steam_api64.dll"
    } else if cfg!(target_os = "macos") {
        "libsteam_api.dylib"
    } else {
        "libsteam_api.so"
    }
}

unsafe fn load_bridge_api(path: &Path) -> Result<(BridgeApi, SteamCapabilities), String> {
    let dependencies = load_support_libraries(path)?;
    let library = load_library(path)?;
    let init = *library
        .get::<InitFn>(b"l4a_steam_bridge_init\0")
        .map_err(|e| e.to_string())?;
    let request_json = *library
        .get::<RequestFn>(b"l4a_steam_bridge_request_json\0")
        .map_err(|e| e.to_string())?;
    let free_string = *library
        .get::<FreeStringFn>(b"l4a_steam_bridge_free_string\0")
        .map_err(|e| e.to_string())?;
    let shutdown = *library
        .get::<ShutdownFn>(b"l4a_steam_bridge_shutdown\0")
        .map_err(|e| e.to_string())?;

    let api = BridgeApi {
        _library: library,
        _dependencies: dependencies,
        init,
        request_json,
        free_string,
        shutdown,
        call_gate: Mutex::new(()),
        shutdown_called: AtomicBool::new(false),
    };

    let raw_init = invoke_raw_string(&api, None)?;
    let parsed: RawInitResponse = serde_json::from_str(&raw_init).map_err(|e| e.to_string())?;
    if !parsed.ok {
        return Err(parsed
            .error
            .unwrap_or_else(|| "Steam bridge 初始化失败".to_string()));
    }

    let caps = SteamCapabilities {
        bridge_available: true,
        bridge_initialized: true,
        bridge_version: parsed.version,
        current_user_steam_id: parsed.current_user_steam_id,
        last_error: None,
    };
    Ok((api, caps))
}

unsafe fn load_library(path: &Path) -> Result<Library, String> {
    #[cfg(target_os = "windows")]
    {
        use libloading::os::windows::{
            Library as WindowsLibrary, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        };
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        WindowsLibrary::load_with_flags(path, flags)
            .map(Library::from)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Library::new(path).map_err(|e| e.to_string())
    }
}

unsafe fn load_support_libraries(path: &Path) -> Result<Vec<Library>, String> {
    #[cfg(target_os = "windows")]
    {
        let _ = path;
        Ok(Vec::new())
    }
    #[cfg(not(target_os = "windows"))]
    {
        use libloading::os::unix::{Library as UnixLibrary, RTLD_GLOBAL, RTLD_NOW};
        let parent = path
            .parent()
            .ok_or_else(|| "无法解析 Steam bridge 父目录".to_string())?;
        let steam_api_path = parent.join(steam_api_library_name());
        if !steam_api_path.exists() {
            return Err(format!("缺少 Steam 运行库: {}", steam_api_path.display()));
        }
        let lib = UnixLibrary::open(Some(&steam_api_path), RTLD_NOW | RTLD_GLOBAL)
            .map(Library::from)
            .map_err(|e| e.to_string())?;
        Ok(vec![lib])
    }
}

fn invoke_raw_string(api: &BridgeApi, request: Option<&str>) -> Result<String, String> {
    let _gate = api
        .call_gate
        .lock()
        .map_err(|_| "Steam bridge 调用锁异常".to_string())?;
    if api.shutdown_called.load(Ordering::SeqCst) {
        return Err("Steam bridge 正在关闭或已卸载".to_string());
    }
    let ptr = if let Some(req) = request {
        let cstr = CString::new(req).map_err(|e| e.to_string())?;
        unsafe { (api.request_json)(cstr.as_ptr()) }
    } else {
        unsafe { (api.init)() }
    };
    if ptr.is_null() {
        return Err("Steam bridge 返回空指针".to_string());
    }
    let s = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    unsafe {
        (api.free_string)(ptr);
    }
    Ok(s)
}
