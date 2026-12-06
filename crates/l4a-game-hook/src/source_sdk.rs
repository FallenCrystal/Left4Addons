//! 32-bit Source Engine (`left4dead2.exe`) `CreateInterface` resolution and `EngineBackend`
//! implementation using binary-verified x86 `extern "thiscall"` vtable slots.

use core::ffi::{c_char, c_void};
use std::ptr;

use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{FALSE, HWND, LPARAM, TRUE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowThreadProcessId, GW_OWNER,
};

use crate::engine_ops::{
    canonicalize_engine_vpk_path, normalize_win_path, EngineBackend, EngineObservation,
    LightweightSessionState,
};
use crate::win_util::{
    acp_bytes_to_utf8, acp_ptr_to_utf8, path_exists_win32, utf8_to_acp_cstring, wide_null,
};

const PREREQUISITE_MODULES: &[&str] = &[
    "engine.dll",
    "client.dll",
    "filesystem_stdio.dll",
    "materialsystem.dll",
    "vstdlib.dll",
    "tier0.dll",
    "inputsystem.dll",
];

// VFileSystem018 (`CFileSystem_Stdio` primary vtable in `filesystem_stdio.dll`)
const FS_SLOT_GET_SEARCH_PATH: usize = 13; // +0x034
const FS_SLOT_ASYNC_FINISH_ALL: usize = 42; // +0x0A8 (`void AsyncFinishAll(int)` -> pass 0)
const FS_SLOT_BEGIN_MAP_ACCESS: usize = 45; // +0x0B4 (`void BeginMapAccess()`)
const FS_SLOT_END_MAP_ACCESS: usize = 46; // +0x0B8 (`void EndMapAccess()`)
const FS_SLOT_ADD_VPK_FILE: usize = 107; // +0x1AC
const FS_SLOT_REMOVE_VPK_FILE: usize = 108; // +0x1B0 (returns void in binary; do NOT type as bool!)
const FS_SLOT_REORDER_OR_ADD_VPK_FILE: usize = 109; // +0x1B4
const FS_SLOT_GET_VPK_FILE_NAMES: usize = 110; // +0x1B8

// Binary-verified from `engine.dll!ShouldLoadAddons` (+0x17B8E2 & +0x17B938 `push 0`):
// Active addon VPKs MUST be mounted at HEAD (`0`) so they sit in `m_VPKFiles[0..k]` AHEAD OF
// `update\pak01_dir.vpk` .. `left4dead2\pak01_dir.vpk` (passing `1` puts them behind `pak01_dir`!).
const PATH_ADD_TO_HEAD: i32 = 0;

// IMemAlloc (`*g_pMemAlloc` in `tier0.dll`)
const MEMALLOC_SLOT_FREE: usize = 5; // +0x014

// VEngineClient013 (`CEngineClient` primary vtable in `engine.dll`)
const ENGINE_SLOT_IS_IN_GAME: usize = 26; // +0x068
const ENGINE_SLOT_IS_CONNECTED: usize = 27; // +0x06C
const ENGINE_SLOT_GET_LEVEL_NAME: usize = 52; // +0x0D0
const ENGINE_SLOT_GET_LEVEL_NAME_SHORT: usize = 53; // +0x0D4
const ENGINE_SLOT_EXECUTE_CLIENT_CMD: usize = 103; // +0x19C

// VMaterialSystem080 (`CMaterialSystem` primary vtable in `materialsystem.dll` @ +0x9C824)
const MATSYS_SLOT_UNCACHE_ALL_MATERIALS: usize = 65; // +0x104 (`ShouldLoadAddons` +0x17B9C4)
const MATSYS_SLOT_CACHE_USED_MATERIALS: usize = 67; // +0x10C
const MATSYS_SLOT_RELOAD_TEXTURES: usize = 68; // +0x110 (`mat_reloadtextures` +0x0CE42)
const MATSYS_SLOT_LOCK: usize = 99; // +0x18C (`ShouldLoadAddons` +0x17B3E6)
const MATSYS_SLOT_UNLOCK: usize = 100; // +0x190 (`ShouldLoadAddons` +0x17B9F7)

// VEngineCvar007 (`CCvar` primary vtable in `vstdlib.dll`)
const CVAR_SLOT_FIND_COMMAND: usize = 15; // +0x03C (`engine.dll` +0x191889..+0x1918D7)
const CONCOMMAND_OFFSET_CALLBACK_V1: usize = 0x18;
const CONCOMMAND_OFFSET_CALLBACK_FLAGS: usize = 0x20;

// VClient016 (`CHLClient` primary vtable in `client.dll`)
const CLIENT_SLOT_RELOAD_SYSTEMS: usize = 87; // +0x15C (`ShouldLoadAddons` +0x17B9B0 -> `client.dll+0xA9650`)

// VClientEntityList003 (`CClientEntityList` in `client.dll`) & `C_BaseAnimating` model-buffer sync
const CLIENT_ENTLIST_SLOT_GET_CLIENT_ENTITY: usize = 3; // +0x00C (`client.dll+0x0B8DF0`, `ret 4`)
const CLIENT_ENTLIST_NUM_ENTRIES: i32 = 4096; // `NUM_ENT_ENTRIES = 0x1000` (`+0x0B8DFA`, covers networked + client-only entities)
const CLIENT_ENTITY_SLOT_GET_BASE_ANIMATING: usize = 42; // +0x0A8 (`CHLClient::InvalidateMdlCache` `+0x0B28E6`)
const CLIENT_ANIMATING_SLOT_ON_NEW_MODEL: usize = 103; // +0x19C (`C_BaseAnimating::OnNewModel` `+0x03B210`)

// InputSystemVersion001 (`CInputSystem` primary vtable in `inputsystem.dll`)
pub const INPUTSYS_SLOT_POLL_INPUT_STATE: usize = 9; // +0x024 (`engine.dll` +0x1FFC88 -> `inputsystem.dll+0x2CD0`)

type CreateInterfaceFn = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;

type FsGetSearchPathFn =
    unsafe extern "thiscall" fn(*mut c_void, *const c_char, bool, *mut c_char, i32) -> i32;
type FsAsyncFinishAllFn = unsafe extern "thiscall" fn(*mut c_void, i32);
type FsBeginMapAccessFn = unsafe extern "thiscall" fn(*mut c_void);
type FsEndMapAccessFn = unsafe extern "thiscall" fn(*mut c_void);
type FsAddVpkFileFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char, i32) -> *mut c_void;
type FsRemoveVpkFileFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char);
type FsReorderOrAddVpkFileFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char, i32);
type FsGetVpkFileNamesFn = unsafe extern "thiscall" fn(*mut c_void, *mut CUtlVectorUtlString);

type MemAllocFreeFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void);

type EngineIsInGameFn = unsafe extern "thiscall" fn(*mut c_void) -> bool;
type EngineIsConnectedFn = unsafe extern "thiscall" fn(*mut c_void) -> bool;
type EngineGetLevelNameFn = unsafe extern "thiscall" fn(*mut c_void) -> *const c_char;
type EngineExecuteClientCmdFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char);

type MatSysVoidFn = unsafe extern "thiscall" fn(*mut c_void);
type MatSysLockFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type MatSysUnlockFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void);

type CvarFindCommandFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char) -> *mut c_void;
type ConCommandCallbackV1Fn = unsafe extern "C" fn();

type ClientReloadSystemsFn = unsafe extern "thiscall" fn(*mut c_void);
type ClientEntListGetClientEntityFn = unsafe extern "thiscall" fn(*mut c_void, i32) -> *mut c_void;
type ClientEntityGetBaseAnimatingFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type ClientAnimatingOnNewModelFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;

/// Binary-verified Source Engine `CUtlString` (`0x10` bytes in L4D2 `filesystem_stdio.dll`).
#[repr(C)]
struct CUtlString {
    p_memory: *mut u8,
    alloc_count: i32,
    grow_size: i32,
    actual_length: i32,
}

/// Binary-verified Source Engine `CUtlVector<CUtlString>` (`0x14` bytes in L4D2 `filesystem_stdio.dll`).
#[repr(C)]
struct CUtlVectorUtlString {
    p_memory: *mut CUtlString,
    alloc_count: i32,
    grow_size: i32,
    size: i32,
    p_elements: *mut CUtlString,
}

const _: () = assert!(core::mem::size_of::<CUtlString>() == 0x10);
const _: () = assert!(core::mem::size_of::<CUtlVectorUtlString>() == 0x14);

struct EnumValveWindowCtx {
    target_pid: u32,
    found_hwnd: HWND,
    found_thread_id: u32,
}

unsafe extern "system" fn enum_valve001_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if lparam == 0 {
        return FALSE;
    }
    let ctx = unsafe { &mut *(lparam as *mut EnumValveWindowCtx) };

    let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
    if !owner.is_null() {
        return TRUE;
    }

    let mut win_pid = 0u32;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut win_pid) };
    if thread_id == 0 || win_pid != ctx.target_pid {
        return TRUE;
    }

    let mut class_buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32) };
    if len <= 0 {
        return TRUE;
    }
    let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
    if class_name.eq_ignore_ascii_case("Valve001") {
        ctx.found_hwnd = hwnd;
        ctx.found_thread_id = thread_id;
        return FALSE;
    }

    TRUE
}

/// Finds the top-level `Valve001` game window owned specifically by `target_pid`
/// (preventing cross-instance confusion if multiple game windows exist).
pub fn find_process_valve001_window(target_pid: u32) -> Option<(HWND, u32)> {
    let mut ctx = EnumValveWindowCtx {
        target_pid,
        found_hwnd: ptr::null_mut(),
        found_thread_id: 0,
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_valve001_proc),
            (&mut ctx as *mut EnumValveWindowCtx) as LPARAM,
        );
    }
    if !ctx.found_hwnd.is_null() && ctx.found_thread_id != 0 {
        Some((ctx.found_hwnd, ctx.found_thread_id))
    } else {
        None
    }
}

unsafe fn query_interface_raw(
    module_name: &str,
    iface_versions: &[&core::ffi::CStr],
) -> Option<*mut c_void> {
    let mod_w = wide_null(module_name);
    let hmod = unsafe { GetModuleHandleW(mod_w.as_ptr()) };
    if hmod.is_null() {
        return None;
    }
    let proc = unsafe { GetProcAddress(hmod, c"CreateInterface".as_ptr().cast::<u8>()) }?;
    let create_interface: CreateInterfaceFn = unsafe { core::mem::transmute(proc) };

    for ver in iface_versions {
        let mut rc = 0i32;
        let ptr = unsafe { create_interface(ver.as_ptr(), &mut rc) };
        if !ptr.is_null() {
            return Some(ptr);
        }
    }
    None
}

unsafe fn resolve_tier0_mem_alloc() -> Option<*mut c_void> {
    let mod_w = wide_null("tier0.dll");
    let hmod = unsafe { GetModuleHandleW(mod_w.as_ptr()) };
    if hmod.is_null() {
        return None;
    }
    let sym = unsafe { GetProcAddress(hmod, c"g_pMemAlloc".as_ptr().cast::<u8>()) }?;
    let global_slot = sym as *const *mut c_void;
    if global_slot.is_null() {
        return None;
    }
    let mem_alloc = unsafe { *global_slot };
    if mem_alloc.is_null() {
        None
    } else {
        Some(mem_alloc)
    }
}

#[inline]
unsafe fn vtable_fn(instance: *mut c_void, slot: usize) -> *const c_void {
    let vtable = unsafe { *(instance as *const *const *const c_void) };
    unsafe { *vtable.add(slot) }
}

/// Resolves `r_flushlod`'s synchronous 0-arg `FnCommandCallbackVoid_t` (`engine.dll+0xD83A0`)
/// directly from `VEngineCvar007::FindCommand("r_flushlod")` without hardcoding RVAs.
unsafe fn resolve_r_flushlod_callback(cvar: *mut c_void) -> Option<ConCommandCallbackV1Fn> {
    if cvar.is_null() {
        return None;
    }
    let raw_find = unsafe { vtable_fn(cvar, CVAR_SLOT_FIND_COMMAND) };
    if raw_find.is_null() {
        return None;
    }
    let find_cmd: CvarFindCommandFn = unsafe { core::mem::transmute(raw_find) };
    let cmd = unsafe { find_cmd(cvar, c"r_flushlod".as_ptr()) };
    if cmd.is_null() {
        return None;
    }
    // Verify bitfield byte at +0x20 has m_bUsingNewCommandCallback == 0 && m_bUsingCommandCallbackInterface == 0
    // (bits 1 and 2 clear; verified in dump at engine.dll+0x6038DC where +0x20 == 0).
    let callback_flags = unsafe { *cmd.cast::<u8>().add(CONCOMMAND_OFFSET_CALLBACK_FLAGS) };
    if (callback_flags & 0x06) != 0 {
        return None;
    }
    unsafe {
        *(cmd.cast::<u8>().add(CONCOMMAND_OFFSET_CALLBACK_V1)
            as *const Option<ConCommandCallbackV1Fn>)
    }
}

/// Captured Source Engine interfaces and target window metadata.
pub struct CapturedEngineContext {
    pub backend: SourceEngineBackend,
    pub input_system: *mut c_void,
    pub game_hwnd: HWND,
}

pub struct SourceEngineBackend {
    pid: u32,
    file_system: *mut c_void,
    engine_client: *mut c_void,
    material_system: *mut c_void,
    client_dll: *mut c_void,
    client_entity_list: *mut c_void,
    mem_alloc: *mut c_void,
    r_flushlod_fn: Option<ConCommandCallbackV1Fn>,
    map_access_active: bool,
    mat_lock_active: bool,
    mat_lock_token: *mut c_void,
}

// SAFETY: `SourceEngineBackend` is exclusively invoked on L4D2's main thread inside
// `hooked_poll_input_state`, synchronized via `MAIN_THREAD_CTX` mutex when initialized
// from `hook_worker_thread`.
unsafe impl Send for SourceEngineBackend {}

impl SourceEngineBackend {
    /// Checks all 7 prerequisite DLLs, resolves `CreateInterface` singletons, `g_pMemAlloc`,
    /// and the `r_flushlod` callback, and locates `target_pid`'s `Valve001` top-level window.
    /// Returns `None` until all are ready.
    pub fn try_capture(target_pid: u32) -> Option<CapturedEngineContext> {
        for module in PREREQUISITE_MODULES {
            let wide = wide_null(module);
            let hmod = unsafe { GetModuleHandleW(wide.as_ptr()) };
            if hmod.is_null() {
                return None;
            }
        }

        let (game_hwnd, _main_thread_id) = find_process_valve001_window(target_pid)?;

        let cvar = unsafe { query_interface_raw("vstdlib.dll", &[c"VEngineCvar007"]) }?;
        let file_system =
            unsafe { query_interface_raw("filesystem_stdio.dll", &[c"VFileSystem018"]) }?;
        let engine_client = unsafe {
            query_interface_raw("engine.dll", &[c"VEngineClient013", c"VEngineClient014"])
        }?;
        let material_system = unsafe {
            query_interface_raw(
                "materialsystem.dll",
                &[c"VMaterialSystem080", c"VMaterialSystem081"],
            )
        }?;
        let client_dll =
            unsafe { query_interface_raw("client.dll", &[c"VClient016", c"VClient017"]) }?;
        let client_entity_list =
            unsafe { query_interface_raw("client.dll", &[c"VClientEntityList003"]) }?;
        let input_system =
            unsafe { query_interface_raw("inputsystem.dll", &[c"InputSystemVersion001"]) }?;
        let mem_alloc = unsafe { resolve_tier0_mem_alloc() }?;

        // Ensure engine ConCommands (`r_flushlod`, `update_addon_paths`) have been registered.
        let r_flushlod_fn = unsafe { resolve_r_flushlod_callback(cvar) }?;

        Some(CapturedEngineContext {
            backend: Self {
                pid: target_pid,
                file_system,
                engine_client,
                material_system,
                client_dll,
                client_entity_list,
                mem_alloc,
                r_flushlod_fn: Some(r_flushlod_fn),
                map_access_active: false,
                mat_lock_active: false,
                mat_lock_token: ptr::null_mut(),
            },
            input_system,
            game_hwnd,
        })
    }

    unsafe fn mem_alloc_free(&self, ptr_to_free: *mut c_void) {
        if self.mem_alloc.is_null() || ptr_to_free.is_null() {
            return;
        }
        let raw_fn = unsafe { vtable_fn(self.mem_alloc, MEMALLOC_SLOT_FREE) };
        let free_fn: MemAllocFreeFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe { free_fn(self.mem_alloc, ptr_to_free) };
    }

    fn query_mod_dir(&self) -> String {
        let mut buf = vec![0u8; 1024];
        let raw_fn = unsafe { vtable_fn(self.file_system, FS_SLOT_GET_SEARCH_PATH) };
        let get_search_path: FsGetSearchPathFn = unsafe { core::mem::transmute(raw_fn) };
        let written = unsafe {
            get_search_path(
                self.file_system,
                c"MOD".as_ptr(),
                false,
                buf.as_mut_ptr().cast::<c_char>(),
                buf.len() as i32,
            )
        };
        if written <= 0 {
            return String::new();
        }
        let decoded = acp_bytes_to_utf8(&buf);
        let first = decoded.split(';').next().unwrap_or("");
        normalize_win_path(first)
    }

    fn query_mounted_vpks(&self) -> Vec<String> {
        let mut vec_utl = CUtlVectorUtlString {
            p_memory: ptr::null_mut(),
            alloc_count: 0,
            grow_size: 0,
            size: 0,
            p_elements: ptr::null_mut(),
        };

        let raw_fn = unsafe { vtable_fn(self.file_system, FS_SLOT_GET_VPK_FILE_NAMES) };
        let get_vpk_names: FsGetVpkFileNamesFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe { get_vpk_names(self.file_system, &mut vec_utl) };

        let count = vec_utl.size.max(0) as usize;
        let mut out = Vec::with_capacity(count);

        if !vec_utl.p_memory.is_null() {
            for idx in 0..count {
                let elem = unsafe { &mut *vec_utl.p_memory.add(idx) };
                if elem.actual_length > 0 && !elem.p_memory.is_null() {
                    let s = unsafe { acp_ptr_to_utf8(elem.p_memory) };
                    let norm = normalize_win_path(&s);
                    if !norm.is_empty() {
                        out.push(norm);
                    }
                }
                if elem.grow_size >= 0 && !elem.p_memory.is_null() {
                    unsafe { self.mem_alloc_free(elem.p_memory.cast::<c_void>()) };
                    elem.p_memory = ptr::null_mut();
                }
            }
            if vec_utl.grow_size >= 0 {
                unsafe { self.mem_alloc_free(vec_utl.p_memory.cast::<c_void>()) };
            }
        }

        out
    }

    fn is_in_game_call(&self) -> bool {
        let raw_fn = unsafe { vtable_fn(self.engine_client, ENGINE_SLOT_IS_IN_GAME) };
        let f: EngineIsInGameFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe { f(self.engine_client) }
    }

    fn is_connected_call(&self) -> bool {
        let raw_fn = unsafe { vtable_fn(self.engine_client, ENGINE_SLOT_IS_CONNECTED) };
        let f: EngineIsConnectedFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe { f(self.engine_client) }
    }

    fn level_name_call(&self) -> String {
        let raw_fn = unsafe { vtable_fn(self.engine_client, ENGINE_SLOT_GET_LEVEL_NAME) };
        let f: EngineGetLevelNameFn = unsafe { core::mem::transmute(raw_fn) };
        let ptr_c = unsafe { f(self.engine_client) };
        unsafe { acp_ptr_to_utf8(ptr_c.cast::<u8>()) }
    }

    fn level_name_short_call(&self) -> String {
        let raw_fn = unsafe { vtable_fn(self.engine_client, ENGINE_SLOT_GET_LEVEL_NAME_SHORT) };
        let f: EngineGetLevelNameFn = unsafe { core::mem::transmute(raw_fn) };
        let ptr_c = unsafe { f(self.engine_client) };
        unsafe { acp_ptr_to_utf8(ptr_c.cast::<u8>()) }
    }

    /// Rebuilds per-model client buffers (`m_CachedBoneData`, `m_Attachments`, `m_flPoseParameter`,
    /// `m_pJiggleBones`, `m_pIk`, and weapon/player attachment indices) on every active
    /// `C_BaseAnimating` after `r_flushlod()` reloads `.mdl` headers.
    ///
    /// Without this step, `CHLClient::InvalidateMdlCache` (`client.dll+0x0B28D0`) only zeroes
    /// `m_pStudioHdr` (`+0x934`) while leaving `m_CachedBoneData` sized for the *previous* model's
    /// `numbones`; if a newly hot-plugged `.mdl` has more bones (e.g. `2 -> 3`), `SetupBones()`
    /// writes past `m_CachedBoneData` and corrupts adjacent `tier0` heap headers!
    unsafe fn refresh_client_animating_models(&self) {
        if self.client_entity_list.is_null() || !self.is_connected_call() {
            return;
        }
        let get_ent_raw = unsafe {
            vtable_fn(
                self.client_entity_list,
                CLIENT_ENTLIST_SLOT_GET_CLIENT_ENTITY,
            )
        };
        if get_ent_raw.is_null() {
            return;
        }
        let get_ent: ClientEntListGetClientEntityFn = unsafe { core::mem::transmute(get_ent_raw) };

        for entnum in 0..CLIENT_ENTLIST_NUM_ENTRIES {
            let ent = unsafe { get_ent(self.client_entity_list, entnum) };
            if ent.is_null() {
                continue;
            }
            let get_anim_raw = unsafe { vtable_fn(ent, CLIENT_ENTITY_SLOT_GET_BASE_ANIMATING) };
            if get_anim_raw.is_null() {
                continue;
            }
            let get_anim: ClientEntityGetBaseAnimatingFn =
                unsafe { core::mem::transmute(get_anim_raw) };
            let anim = unsafe { get_anim(ent) };
            if anim.is_null() {
                continue;
            }
            let on_new_model_raw = unsafe { vtable_fn(anim, CLIENT_ANIMATING_SLOT_ON_NEW_MODEL) };
            if on_new_model_raw.is_null() {
                continue;
            }
            let on_new_model: ClientAnimatingOnNewModelFn =
                unsafe { core::mem::transmute(on_new_model_raw) };
            let _ = unsafe { on_new_model(anim) };
        }
    }
}

impl EngineBackend for SourceEngineBackend {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn observe_lightweight(&mut self) -> LightweightSessionState {
        LightweightSessionState {
            is_connected: self.is_connected_call(),
            is_in_game: self.is_in_game_call(),
            level_name_short: self.level_name_short_call(),
        }
    }

    fn observe(&mut self) -> EngineObservation {
        EngineObservation {
            is_connected: self.is_connected_call(),
            is_in_game: self.is_in_game_call(),
            level_name: self.level_name_call(),
            level_name_short: self.level_name_short_call(),
            mod_dir: self.query_mod_dir(),
            mounted_vpks: self.query_mounted_vpks(),
        }
    }

    fn begin_filesystem_mutation(&mut self, lock_render_thread: bool) {
        unsafe {
            let finish_raw = vtable_fn(self.file_system, FS_SLOT_ASYNC_FINISH_ALL);
            let finish_fn: FsAsyncFinishAllFn = core::mem::transmute(finish_raw);
            finish_fn(self.file_system, 0);

            if !self.map_access_active {
                let begin_raw = vtable_fn(self.file_system, FS_SLOT_BEGIN_MAP_ACCESS);
                let begin_fn: FsBeginMapAccessFn = core::mem::transmute(begin_raw);
                begin_fn(self.file_system);
                self.map_access_active = true;
            }

            if lock_render_thread && !self.mat_lock_active {
                let lock_raw = vtable_fn(self.material_system, MATSYS_SLOT_LOCK);
                let lock_fn: MatSysLockFn = core::mem::transmute(lock_raw);
                self.mat_lock_token = lock_fn(self.material_system);
                self.mat_lock_active = true;
            }
        }
    }

    fn unlock_render_thread(&mut self) {
        unsafe {
            if self.mat_lock_active {
                let token = self.mat_lock_token;
                self.mat_lock_token = ptr::null_mut();
                self.mat_lock_active = false;
                let unlock_raw = vtable_fn(self.material_system, MATSYS_SLOT_UNLOCK);
                let unlock_fn: MatSysUnlockFn = core::mem::transmute(unlock_raw);
                unlock_fn(self.material_system, token);
            }
        }
    }

    fn end_filesystem_mutation(&mut self) {
        self.unlock_render_thread();
        unsafe {
            if self.map_access_active {
                self.map_access_active = false;
                let end_raw = vtable_fn(self.file_system, FS_SLOT_END_MAP_ACCESS);
                let end_fn: FsEndMapAccessFn = core::mem::transmute(end_raw);
                end_fn(self.file_system);
            }
        }
    }

    fn add_vpk_head(&mut self, path: &str) {
        let norm = canonicalize_engine_vpk_path(path);
        let Some(c_str) = utf8_to_acp_cstring(&norm) else {
            return;
        };
        let raw_fn = unsafe { vtable_fn(self.file_system, FS_SLOT_ADD_VPK_FILE) };
        let add_vpk: FsAddVpkFileFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe {
            let _ = add_vpk(
                self.file_system,
                c_str.as_ptr().cast::<c_char>(),
                PATH_ADD_TO_HEAD,
            );
        }
    }

    fn reorder_or_add_vpk_head(&mut self, path: &str) {
        let norm = canonicalize_engine_vpk_path(path);
        let Some(c_str) = utf8_to_acp_cstring(&norm) else {
            return;
        };
        let raw_fn = unsafe { vtable_fn(self.file_system, FS_SLOT_REORDER_OR_ADD_VPK_FILE) };
        let reorder_or_add: FsReorderOrAddVpkFileFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe {
            reorder_or_add(
                self.file_system,
                c_str.as_ptr().cast::<c_char>(),
                PATH_ADD_TO_HEAD,
            );
        }
    }

    fn remove_vpk(&mut self, path: &str) {
        let Some(c_str) = utf8_to_acp_cstring(path) else {
            return;
        };
        let raw_fn = unsafe { vtable_fn(self.file_system, FS_SLOT_REMOVE_VPK_FILE) };
        let remove_vpk: FsRemoveVpkFileFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe {
            remove_vpk(self.file_system, c_str.as_ptr().cast::<c_char>());
        }
    }

    fn execute_client_cmd(&mut self, cmd: &str) {
        let Some(c_cmd) = utf8_to_acp_cstring(cmd) else {
            return;
        };
        let raw_fn = unsafe { vtable_fn(self.engine_client, ENGINE_SLOT_EXECUTE_CLIENT_CMD) };
        let exec_cmd: EngineExecuteClientCmdFn = unsafe { core::mem::transmute(raw_fn) };
        unsafe {
            exec_cmd(self.engine_client, c_cmd.as_ptr().cast::<c_char>());
        }
    }

    fn reload_models_and_materials_locked(&mut self) {
        unsafe {
            // 1. UncacheAllMaterials (slot 65, +0x104): uncaches unused .vmts & evicts unused .vtfs
            //    WITHOUT calling CacheUsedMaterials (slot 67) before CMDLCache headers are flushed!
            let uncache_raw = vtable_fn(self.material_system, MATSYS_SLOT_UNCACHE_ALL_MATERIALS);
            let uncache_fn: MatSysVoidFn = core::mem::transmute(uncache_raw);
            uncache_fn(self.material_system);

            // 2. Synchronous r_flushlod (`CModelLoader::Studio_ReloadModels(true)`):
            //    invalidates client & server CStudioHdr pointers, calls `g_pMDLCache->Flush(0x7FFFFF7B)`
            //    (evicting BOTH MDLCACHE_STUDIOHDR and MDLCACHE_STUDIOHWDATA), and reloads all
            //    active .mdl + .vtx + .vvd models from the updated VPK priority order.
            if let Some(flush_lod) = self.r_flushlod_fn {
                flush_lod();
            } else {
                self.execute_client_cmd("r_flushlod");
            }

            // 2b. Resize `m_CachedBoneData`, `m_Attachments`, pose parameters, jigglebones, and IK
            //     on all active client `C_BaseAnimating` entities (`OnNewModel()` slot 103) so models
            //     whose bone count increased (`new_numbones > old_numbones`) never overflow the heap!
            self.refresh_client_animating_models();

            // 3. CacheUsedMaterials (slot 67, +0x10C): re-precaches active .vmt materials now that
            //    CMDLCache headers & hardware meshes have matching checksums.
            let cache_used_raw = vtable_fn(self.material_system, MATSYS_SLOT_CACHE_USED_MATERIALS);
            let cache_used_fn: MatSysVoidFn = core::mem::transmute(cache_used_raw);
            cache_used_fn(self.material_system);

            // 4. CHLClient::vslot[87] (+0x15C -> `client.dll+0x150BB0`): rebuilds global
            //    `particles_manifest.txt` via `CParticleSystemMgr::DeallocateAllParticleSystems`.
            //    CRITICAL (`36716.dmp` `client.dll+0x151338` read `0x000002BF`):
            //    `ShouldLoadAddons` ONLY runs at the Main Menu (`!is_connected`)! Calling slot 87
            //    in-game wipes `m_pDef` on live `CNewParticleEffect`s and evicts per-map
            //    `maps/<map>_particles.txt` definitions (e.g. Deathcraft II `'torchsmoke'`).
            if !self.client_dll.is_null() && !self.is_connected_call() {
                let client_reload_raw = vtable_fn(self.client_dll, CLIENT_SLOT_RELOAD_SYSTEMS);
                let client_reload_fn: ClientReloadSystemsFn =
                    core::mem::transmute(client_reload_raw);
                client_reload_fn(self.client_dll);
            }
        }
    }

    fn reload_textures_unlocked(&mut self) {
        // CRITICAL (`materialsystem.dll` +0x132C0 -> `ForceSingleThreaded` +0x12230):
        // `ReloadTextures` calls `ForceSingleThreaded()`, which sets `m_ThreadMode (+0x29E0) = 0`.
        // If `IMaterialSystem::Lock()` (+0x11540) were still held when `m_ThreadMode` was 2
        // (`mat_queue_mode 2`), `Unlock()` (+0xFE50) would see `m_ThreadMode == 0` and skip
        // releasing `[0x100FED78]`/`[0x100FED7C]`, deadlocking the queued render worker thread!
        // Releasing `Unlock()` first while keeping `BeginMapAccess()` held makes `Lock`/`Unlock`
        // 100% symmetric and lets `BeginFrame` (+0x13D36) seamlessly resume `mat_queue_mode 2`.
        self.unlock_render_thread();
        unsafe {
            let reload_tex_raw = vtable_fn(self.material_system, MATSYS_SLOT_RELOAD_TEXTURES);
            let reload_tex_fn: MatSysVoidFn = core::mem::transmute(reload_tex_raw);
            reload_tex_fn(self.material_system);
        }
    }

    fn path_exists_on_disk(&self, path: &str) -> bool {
        path_exists_win32(path)
    }
}
