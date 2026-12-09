//! 32-bit Source Engine (`left4dead2.exe`) `CreateInterface` resolution and `EngineBackend`
//! implementation using binary-verified x86 `extern "thiscall"` vtable slots.

use core::ffi::{c_char, c_void};
use std::ptr;

use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{FALSE, HWND, LPARAM, TRUE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
    PAGE_WRITECOPY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowThreadProcessId, GW_OWNER,
};

use crate::engine_ops::{
    canonicalize_engine_vpk_path, normalize_win_path, vpk_match_key, EngineBackend,
    EngineObservation, LightweightSessionState,
};
use crate::win_util::{
    acp_bytes_to_utf8, acp_ptr_to_utf8, path_exists_win32, try_long_path_utf8, utf8_to_acp_cstring,
    utf8_vpk_path_to_acp_cstring, wide_null,
};
use crate::x86_introspect::{
    decode_dynamic_prop_bone_followers, decode_server_invalidate_mdl_cache,
    decode_set_model_bone_cache_destroy, verify_create_bone_followers_prologue,
    DecodedFollowerSolidSync,
};
use std::collections::HashMap;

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
const FS_SLOT_ASYNC_SUSPEND: usize = 45; // +0x0B4 (`void AsyncSuspend()`, retail `ResourceLocker`)
const FS_SLOT_ASYNC_RESUME: usize = 46; // +0x0B8 (`void AsyncResume()`, retail `ResourceLocker`)
const FS_SLOT_REGISTER_FILE_WHITELIST: usize = 92; // +0x170 (`filesystem_stdio.dll+0x49A0`, `mov edi, [esi+0x10]`)
const FS_SLOT_ADD_VPK_FILE: usize = 107; // +0x1AC
const FS_SLOT_REMOVE_VPK_FILE: usize = 108; // +0x1B0 (returns void in binary; do NOT type as bool!)
const FS_SLOT_REORDER_OR_ADD_VPK_FILE: usize = 109; // +0x1B4
const FS_SLOT_GET_VPK_FILE_NAMES: usize = 110; // +0x1B8
const FS_WHITELIST_PTR_OFFSET: usize = 0x10; // `CBaseFileSystem::m_pWhiteList` (`+0x10`)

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
const ENGINE_SLOT_GET_NET_CHANNEL_INFO: usize = 74; // +0x128 (`engine.dll+0x5DDA0`)
const ENGINE_SLOT_EXECUTE_CLIENT_CMD: usize = 103; // +0x19C

// CNetChan (`INetChannel` primary vtable in `engine.dll`) & `SVC_ServerInfo` (`engine.dll+0x356F04`)
const NETCHAN_SLOT_REGISTER_MESSAGE: usize = 29; // +0x074 (`engine.dll+0x1BA330`, `lea ecx, [ebx+0x4210]`)
const NETMSG_SLOT_GET_TYPE: usize = 8; // +0x020 (`SVC_ServerInfo` -> `8`)
const NETMSG_SLOT_GET_NAME: usize = 10; // +0x028 (`SVC_ServerInfo` -> `"svc_ServerInfo"`)
const NETMSG_SLOT_GET_SIZE: usize = 13; // +0x034 (`SVC_ServerInfo` -> `0x6B0`)
const SVC_SERVER_INFO_TYPE: i32 = 8;
const SVC_SERVER_INFO_SIZE: i32 = 0x6B0;
const SVC_SERVER_INFO_IS_VANILLA_OFFSET: usize = 0x5D; // `bool m_bIsVanilla` (`addonconfig.cfg` `RestrictAddons`)
const SVC_SERVER_INFO_MISSION_PTR_OFFSET: usize = 0x8C;
const SVC_SERVER_INFO_MODE_PTR_OFFSET: usize = 0x90;
const SVC_SERVER_INFO_MISSION_BUF_OFFSET: usize = 0x4A4;
const SVC_SERVER_INFO_MODE_BUF_OFFSET: usize = 0x5A8;
const SVC_SERVER_INFO_STR_BUF_LEN: usize = 0x104;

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

// ServerGameDLL005 (`CServerGameDLL` in `server.dll`), `CBaseAnimating` & `CDynamicProp` sync
const SERVER_SLOT_INVALIDATE_MDL_CACHE: usize = 34; // +0x088 (`engine.dll+0x0EAB7D` -> `server.dll+0x0F29F0`)
const SERVER_ANIMATING_SLOT_SET_MODEL: usize = 27; // +0x06C (`CBaseAnimating::SetModel` `server.dll+0x038980`)
const SERVER_DYNAMIC_PROP_SLOT_UPDATE_ON_REMOVE: usize = 115; // +0x1CC (`CDynamicProp::UpdateOnRemove` `server.dll+0x196B00`)
const SERVER_DYNAMIC_PROP_SLOT_CREATE_VPHYSICS: usize = 163; // +0x28C (`CDynamicProp::CreateVPhysics` `server.dll+0x19B8E0`)
const SERVER_MAX_ENT_WALK_STEPS: usize = 16_384; // `NUM_ENT_ENTRIES = 4096`, generous cycle guard
const FSOLID_NOT_SOLID: u16 = 0x0004;

// InputSystemVersion001 (`CInputSystem` primary vtable in `inputsystem.dll`)
pub const INPUTSYS_SLOT_POLL_INPUT_STATE: usize = 9; // +0x024 (`engine.dll` +0x1FFC88 -> `inputsystem.dll+0x2CD0`)

type CreateInterfaceFn = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;

type FsGetSearchPathFn =
    unsafe extern "thiscall" fn(*mut c_void, *const c_char, bool, *mut c_char, i32) -> i32;
type FsAsyncFinishAllFn = unsafe extern "thiscall" fn(*mut c_void, i32);
type FsAsyncSuspendFn = unsafe extern "thiscall" fn(*mut c_void);
type FsAsyncResumeFn = unsafe extern "thiscall" fn(*mut c_void);
type FsAddVpkFileFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char, i32) -> *mut c_void;
type FsRemoveVpkFileFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char);
type FsReorderOrAddVpkFileFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char, i32);
type FsGetVpkFileNamesFn = unsafe extern "thiscall" fn(*mut c_void, *mut CUtlVectorUtlString);

type MemAllocFreeFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void);

type EngineIsInGameFn = unsafe extern "thiscall" fn(*mut c_void) -> bool;
type EngineIsConnectedFn = unsafe extern "thiscall" fn(*mut c_void) -> bool;
type EngineGetLevelNameFn = unsafe extern "thiscall" fn(*mut c_void) -> *const c_char;
type EngineGetNetChannelInfoFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type EngineExecuteClientCmdFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char);

type GetBaseLocalClientFn = unsafe extern "C" fn() -> *mut c_void;
type PureWhitelistIsFullyPureFn = unsafe extern "thiscall" fn(*const c_void) -> bool;
type NetMsgGetIntFn = unsafe extern "thiscall" fn(*const c_void) -> i32;
type NetMsgGetNameFn = unsafe extern "thiscall" fn(*const c_void) -> *const c_char;

type MatSysVoidFn = unsafe extern "thiscall" fn(*mut c_void);
type MatSysLockFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type MatSysUnlockFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void);

type CvarFindCommandFn = unsafe extern "thiscall" fn(*mut c_void, *const c_char) -> *mut c_void;
type ConCommandCallbackV1Fn = unsafe extern "C" fn();

type ClientReloadSystemsFn = unsafe extern "thiscall" fn(*mut c_void);
type ClientEntListGetClientEntityFn = unsafe extern "thiscall" fn(*mut c_void, i32) -> *mut c_void;
type ClientEntityGetBaseAnimatingFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type ClientAnimatingOnNewModelFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;

type ServerNextEntFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void) -> *mut c_void;
type RtDynamicCastFn =
    unsafe extern "C" fn(*mut c_void, i32, *const c_void, *const c_void, i32) -> *mut c_void;
type StudioDestroyBoneCacheFn = unsafe extern "C" fn(u32);
type ServerThiscallVoidFn = unsafe extern "thiscall" fn(*mut c_void);
type CollisionSetSolidFlagsFn = unsafe extern "thiscall" fn(*mut c_void, i32);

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

#[derive(Clone, Copy)]
struct PureWhitelistIntrospection {
    get_base_local_client_fn: GetBaseLocalClientFn,
    whitelist_ptr_offset: usize,
    is_in_fully_pure_mode_fn: PureWhitelistIsFullyPureFn,
}

#[repr(C)]
struct CUtlVectorPtr {
    p_memory: *const *mut c_void,
    alloc_count: i32,
    grow_size: i32,
    size: i32,
    p_elements: *const *mut c_void,
}

const _: () = assert!(core::mem::size_of::<CUtlVectorPtr>() == 0x14);

unsafe fn query_pe32_image_bounds(module_name: &str) -> Option<(usize, usize)> {
    let mod_w = wide_null(module_name);
    let hmod = unsafe { GetModuleHandleW(mod_w.as_ptr()) };
    if hmod.is_null() {
        return None;
    }
    let base = hmod as usize;
    let dos_magic = unsafe { core::ptr::read_unaligned(base as *const u16) };
    if dos_magic != 0x5A4D {
        return None;
    }
    let lfanew = unsafe { core::ptr::read_unaligned((base + 0x3C) as *const i32) };
    if !(0x40..=0x1000).contains(&lfanew) {
        return None;
    }
    let nt = base.wrapping_add(lfanew as usize);
    let pe_sig = unsafe { core::ptr::read_unaligned(nt as *const u32) };
    if pe_sig != 0x0000_4550 {
        return None;
    }
    let opt = nt + 24;
    let opt_magic = unsafe { core::ptr::read_unaligned(opt as *const u16) };
    if opt_magic != 0x010B {
        return None;
    }
    let size_of_image = unsafe { core::ptr::read_unaligned((opt + 56) as *const u32) } as usize;
    (size_of_image >= 0x1000).then_some((base, size_of_image))
}

#[inline]
fn is_readable_range(addr: usize, len: usize) -> bool {
    if addr == 0 {
        return false;
    }
    if len == 0 {
        return true;
    }
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    let mut cur = addr;
    while cur < end {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { core::mem::zeroed() };
        let queried = unsafe {
            VirtualQuery(
                cur as *const c_void,
                &mut mbi,
                core::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if queried == 0 || mbi.State != MEM_COMMIT {
            return false;
        }
        if (mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD)) != 0 {
            return false;
        }
        let base_prot = mbi.Protect & 0xFF;
        let readable = matches!(
            base_prot,
            PAGE_READONLY
                | PAGE_READWRITE
                | PAGE_WRITECOPY
                | PAGE_EXECUTE_READ
                | PAGE_EXECUTE_READWRITE
                | PAGE_EXECUTE_WRITECOPY
        );
        if !readable {
            return false;
        }
        let region_end = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
        if region_end <= cur {
            return false;
        }
        cur = region_end;
    }
    true
}

#[inline]
fn addr_in_bounds(addr: usize, len: usize, bounds: (usize, usize)) -> bool {
    let (base, size) = bounds;
    addr >= base && len <= size && (addr - base) <= size - len && is_readable_range(addr, len)
}

#[inline]
unsafe fn decode_e8_call_target(call_addr: usize, bounds: (usize, usize)) -> Option<usize> {
    if !addr_in_bounds(call_addr, 5, bounds) {
        return None;
    }
    let op = unsafe { *(call_addr as *const u8) };
    if op != 0xE8 {
        return None;
    }
    let rel = unsafe { core::ptr::read_unaligned((call_addr + 1) as *const i32) };
    let target = (call_addr as u32).wrapping_add(5).wrapping_add(rel as u32) as usize;
    addr_in_bounds(target, 8, bounds).then_some(target)
}

/// Structurally resolves `GetBaseLocalClient()`, `CClientState::m_pPureServerWhitelist` (`+0x3207C`),
/// and `CPureServerWhitelist::IsInFullyPureMode()` (`+0x88`) from `VEngineClient013` slots 26/27 and
/// `VEngineCvar007::FindCommand("sv_pure")` (`sv_pure_f` -> `CL_PrintPureServerWhitelist`), with zero
/// hardcoded RVAs.
unsafe fn resolve_pure_whitelist_introspection(
    engine_client: *mut c_void,
    cvar: *mut c_void,
    engine_bounds: (usize, usize),
) -> Option<PureWhitelistIntrospection> {
    if engine_client.is_null() || cvar.is_null() {
        return None;
    }
    let slot26 = unsafe { vtable_fn(engine_client, ENGINE_SLOT_IS_IN_GAME) } as usize;
    let slot27 = unsafe { vtable_fn(engine_client, ENGINE_SLOT_IS_CONNECTED) } as usize;
    let get_cl = unsafe { decode_e8_call_target(slot26, engine_bounds) }?;
    if unsafe { decode_e8_call_target(slot27, engine_bounds) } != Some(get_cl) {
        return None;
    }

    let raw_find = unsafe { vtable_fn(cvar, CVAR_SLOT_FIND_COMMAND) };
    if raw_find.is_null() {
        return None;
    }
    let find_cmd: CvarFindCommandFn = unsafe { core::mem::transmute(raw_find) };
    let cmd = unsafe { find_cmd(cvar, c"sv_pure".as_ptr()) };
    if cmd.is_null() {
        return None;
    }
    // `sv_pure` uses `FnCommandCallback_t` (`m_bUsingNewCommandCallback == 1`, `m_bUsingCommandCallbackInterface == 0`).
    let callback_flags = unsafe { *cmd.cast::<u8>().add(CONCOMMAND_OFFSET_CALLBACK_FLAGS) };
    if (callback_flags & 0x04) != 0 {
        return None;
    }
    let sv_pure_fn =
        unsafe { *(cmd.cast::<u8>().add(CONCOMMAND_OFFSET_CALLBACK_V1) as *const usize) };
    if !addr_in_bounds(sv_pure_fn, 0xE0, engine_bounds) {
        return None;
    }

    for off in 0..0xD0usize {
        if unsafe { decode_e8_call_target(sv_pure_fn + off, engine_bounds) } != Some(get_cl) {
            continue;
        }
        for off2 in 5..0x28usize {
            let Some(cand) =
                (unsafe { decode_e8_call_target(sv_pure_fn + off + off2, engine_bounds) })
            else {
                continue;
            };
            if !addr_in_bounds(cand, 0x2C, engine_bounds) {
                continue;
            }
            if unsafe { decode_e8_call_target(cand, engine_bounds) } != Some(get_cl) {
                continue;
            }
            let b5 = unsafe { *((cand + 5) as *const u8) };
            let b6 = unsafe { *((cand + 6) as *const u8) };
            let b11 = unsafe { *((cand + 11) as *const u8) };
            if b5 != 0x83 || b6 != 0xB8 || b11 != 0x00 {
                continue;
            }
            let wl_off = unsafe { core::ptr::read_unaligned((cand + 7) as *const u32) } as usize;
            if !(0x100..=0x100_000).contains(&wl_off) || !wl_off.is_multiple_of(4) {
                continue;
            }
            for off3 in 12..0x24usize {
                let op0 = unsafe { *((cand + off3) as *const u8) };
                let op1 = unsafe { *((cand + off3 + 1) as *const u8) };
                let disp =
                    unsafe { core::ptr::read_unaligned((cand + off3 + 2) as *const u32) } as usize;
                if op0 == 0x8B && op1 == 0x88 && disp == wl_off {
                    if let Some(fully_pure_addr) =
                        unsafe { decode_e8_call_target(cand + off3 + 6, engine_bounds) }
                    {
                        return Some(PureWhitelistIntrospection {
                            get_base_local_client_fn: unsafe {
                                core::mem::transmute::<usize, GetBaseLocalClientFn>(get_cl)
                            },
                            whitelist_ptr_offset: wl_off,
                            is_in_fully_pure_mode_fn: unsafe {
                                core::mem::transmute::<usize, PureWhitelistIsFullyPureFn>(
                                    fully_pure_addr,
                                )
                            },
                        });
                    }
                }
            }
        }
    }

    None
}

/// Verifies `VFileSystem018::RegisterFileWhitelist` (`slot 92`) reads `CBaseFileSystem::m_pWhiteList`
/// at `+0x10` (`8B 7E 10`, `mov edi, [esi + 0x10]`) as a secondary `sv_pure >= 1` fallback anchor.
unsafe fn verify_fs_whitelist_ptr_layout(file_system: *mut c_void) -> bool {
    let Some(fs_bounds) = (unsafe { query_pe32_image_bounds("filesystem_stdio.dll") }) else {
        return false;
    };
    let slot_fn = unsafe { vtable_fn(file_system, FS_SLOT_REGISTER_FILE_WHITELIST) } as usize;
    if !addr_in_bounds(slot_fn, 0x30, fs_bounds) {
        return false;
    }
    for off in 0..0x2Cusize {
        let p = (slot_fn + off) as *const u8;
        if unsafe {
            *p == 0x8B && *p.add(1) == 0x7E && *p.add(2) == (FS_WHITELIST_PTR_OFFSET as u8)
        } {
            return true;
        }
    }
    false
}

/// Enumerates committed, initialized, non-executable, non-discardable PE32 data sections
/// (`.rdata` / `.data`) so RTTI & vtable scans never touch uncommitted BSS/gap pages.
unsafe fn query_pe32_data_sections(module_name: &str) -> Option<Vec<(usize, usize)>> {
    let mod_w = wide_null(module_name);
    let hmod = unsafe { GetModuleHandleW(mod_w.as_ptr()) };
    if hmod.is_null() {
        return None;
    }
    let base = hmod as usize;
    let dos_magic = unsafe { core::ptr::read_unaligned(base as *const u16) };
    if dos_magic != 0x5A4D {
        return None;
    }
    let lfanew = unsafe { core::ptr::read_unaligned((base + 0x3C) as *const i32) };
    if !(0x40..=0x1000).contains(&lfanew) {
        return None;
    }
    let nt = base.wrapping_add(lfanew as usize);
    if unsafe { core::ptr::read_unaligned(nt as *const u32) } != 0x0000_4550 {
        return None;
    }
    let num_sections = unsafe { core::ptr::read_unaligned((nt + 6) as *const u16) } as usize;
    let opt_hdr_size = unsafe { core::ptr::read_unaligned((nt + 20) as *const u16) } as usize;
    if !(1..=64).contains(&num_sections) || opt_hdr_size < 0xE0 {
        return None;
    }
    let opt = nt + 24;
    if unsafe { core::ptr::read_unaligned(opt as *const u16) } != 0x010B {
        return None;
    }
    let size_of_image = unsafe { core::ptr::read_unaligned((opt + 56) as *const u32) } as usize;
    let bounds = (base, size_of_image);
    let sec_table = opt + opt_hdr_size;
    if !addr_in_bounds(sec_table, num_sections * 40, bounds) {
        return None;
    }

    let mut sections = Vec::new();
    for idx in 0..num_sections {
        let sh = sec_table + idx * 40;
        let virtual_size = unsafe { core::ptr::read_unaligned((sh + 8) as *const u32) } as usize;
        let virtual_addr = unsafe { core::ptr::read_unaligned((sh + 12) as *const u32) } as usize;
        let raw_size = unsafe { core::ptr::read_unaligned((sh + 16) as *const u32) } as usize;
        let ch = unsafe { core::ptr::read_unaligned((sh + 36) as *const u32) };

        // Require readable initialized data, excluding executable (`.text`) and discardable (`.reloc`).
        const SCN_MEM_READ: u32 = 0x4000_0000;
        const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
        const SCN_MEM_DISCARDABLE: u32 = 0x0200_0000;
        if raw_size == 0
            || virtual_size == 0
            || (ch & SCN_MEM_READ) == 0
            || (ch & (SCN_MEM_EXECUTE | SCN_MEM_DISCARDABLE)) != 0
        {
            continue;
        }
        let span = virtual_size.min(raw_size);
        let sec_start = base.wrapping_add(virtual_addr);
        if addr_in_bounds(sec_start, span, bounds) {
            sections.push((sec_start, span));
        }
    }

    (!sections.is_empty()).then_some(sections)
}

unsafe fn verify_rtti_type_descriptor(
    td_addr: usize,
    expected_name_nul: &[u8],
    bounds: (usize, usize),
) -> Option<usize> {
    if !td_addr.is_multiple_of(4) || !addr_in_bounds(td_addr, 8 + expected_name_nul.len(), bounds) {
        return None;
    }
    let vft = unsafe { *(td_addr as *const usize) };
    if !addr_in_bounds(vft, 4, bounds) {
        return None;
    }
    let name_slice =
        unsafe { core::slice::from_raw_parts((td_addr + 8) as *const u8, expected_name_nul.len()) };
    (name_slice == expected_name_nul).then_some(vft)
}

unsafe fn find_rtti_type_descriptor(
    data_sections: &[(usize, usize)],
    type_info_vft: usize,
    mangled_name_nul: &[u8],
) -> Option<usize> {
    let min_len = 8 + mangled_name_nul.len();
    for &(sec_base, sec_len) in data_sections {
        if sec_len < min_len || !is_readable_range(sec_base, sec_len) {
            continue;
        }
        let bytes = unsafe { core::slice::from_raw_parts(sec_base as *const u8, sec_len) };
        let limit = sec_len - min_len;
        let mut off = 0usize;
        while off <= limit {
            let td_addr = sec_base + off;
            if td_addr.is_multiple_of(4)
                && unsafe { *(td_addr as *const usize) } == type_info_vft
                && &bytes[off + 8..off + 8 + mangled_name_nul.len()] == mangled_name_nul
            {
                return Some(td_addr);
            }
            off += 4;
        }
    }
    None
}

unsafe fn find_primary_vtable_by_rtti(
    data_sections: &[(usize, usize)],
    td_addr: usize,
    min_slots: usize,
    image_bounds: (usize, usize),
) -> Option<*const *const c_void> {
    let mut col_addrs = Vec::new();
    for &(sec_base, sec_len) in data_sections {
        if sec_len < 16 || !is_readable_range(sec_base, sec_len) {
            continue;
        }
        let mut off = 0usize;
        while off <= sec_len - 16 {
            let addr = sec_base + off;
            if addr.is_multiple_of(4) {
                let words = unsafe { core::slice::from_raw_parts(addr as *const usize, 4) };
                // Primary `RTTICompleteObjectLocator`: `signature == 0, offset == 0, cdOffset == 0, pTypeDescriptor == td_addr`
                if words[0] == 0 && words[1] == 0 && words[2] == 0 && words[3] == td_addr {
                    col_addrs.push(addr);
                }
            }
            off += 4;
        }
    }

    for col_addr in col_addrs {
        for &(sec_base, sec_len) in data_sections {
            let need = 4 + min_slots * 4;
            if sec_len < need || !is_readable_range(sec_base, sec_len) {
                continue;
            }
            let mut off = 0usize;
            while off <= sec_len - need {
                let ref_addr = sec_base + off;
                if ref_addr.is_multiple_of(4) && unsafe { *(ref_addr as *const usize) } == col_addr
                {
                    let vtable_addr = ref_addr + 4;
                    let slot0 = unsafe { *(vtable_addr as *const usize) };
                    if addr_in_bounds(slot0, 4, image_bounds) {
                        return Some(vtable_addr as *const *const c_void);
                    }
                }
                off += 4;
            }
        }
    }

    None
}

#[repr(C)]
struct PhysFollowerEntry {
    bone_index: i32,
    follower_ehandle: u32,
}

#[derive(Clone, Copy)]
struct ServerAnimIntrospection {
    g_ent_list: *mut c_void,
    next_ent_fn: ServerNextEntFn,
    rt_dynamic_cast_fn: RtDynamicCastFn,
    cbase_entity_rtti: *const c_void,
    cbase_animating_rtti: *const c_void,
    cdynamic_prop_rtti: *const c_void,
    bone_cache_handle_offset: usize,
    studio_destroy_bone_cache_fn: StudioDestroyBoneCacheFn,
    bone_follower_mgr_offset: usize,
    destroy_bone_followers_fn: ServerThiscallVoidFn,
    create_bone_followers_fn: ServerThiscallVoidFn,
    solid_sync: Option<DecodedFollowerSolidSync>,
}

impl ServerAnimIntrospection {
    #[inline]
    unsafe fn lookup_entity_by_ehandle(&self, ehandle: u32) -> *mut c_void {
        if ehandle == u32::MAX || self.g_ent_list.is_null() {
            return ptr::null_mut();
        }
        let idx = (ehandle & 0x0FFF) as usize;
        let serial = ehandle >> 12;
        // `CEntInfo` is 16 bytes (`{ m_pEntity, m_SerialNumber, m_pPrev, m_pNext }`) starting at `gEntList + 4`.
        let info = unsafe { self.g_ent_list.cast::<u8>().add(4 + idx * 16) };
        let ent = unsafe { *(info as *const *mut c_void) };
        let ent_serial = unsafe { *(info.add(4) as *const u32) };
        if !ent.is_null() && ent_serial == serial {
            ent
        } else {
            ptr::null_mut()
        }
    }

    unsafe fn any_follower_not_solid(&self, mgr: *const u8, num_bones: usize) -> bool {
        let Some(sync) = self.solid_sync else {
            return false;
        };
        let list_mem = unsafe { *(mgr.add(4) as *const *const PhysFollowerEntry) };
        if list_mem.is_null() {
            return false;
        }
        let cap = num_bones.min(256);
        for i in 0..cap {
            let ehandle = unsafe { (*list_mem.add(i)).follower_ehandle };
            let bf = unsafe { self.lookup_entity_by_ehandle(ehandle) };
            if !bf.is_null() {
                let flags =
                    unsafe { *(bf.cast::<u8>().add(sync.solid_flags_entity_offset) as *const u16) };
                return (flags & FSOLID_NOT_SOLID) != 0;
            }
        }
        false
    }

    unsafe fn apply_not_solid_to_followers(&self, mgr: *const u8) {
        let Some(sync) = self.solid_sync else {
            return;
        };
        let num_bones = unsafe { *(mgr as *const i32) };
        if num_bones <= 0 {
            return;
        }
        let list_mem = unsafe { *(mgr.add(4) as *const *const PhysFollowerEntry) };
        if list_mem.is_null() {
            return;
        }
        let set_solid_flags: CollisionSetSolidFlagsFn =
            unsafe { core::mem::transmute(sync.set_solid_flags_va as usize) };
        let cap = (num_bones as usize).min(256);
        for i in 0..cap {
            let ehandle = unsafe { (*list_mem.add(i)).follower_ehandle };
            let bf = unsafe { self.lookup_entity_by_ehandle(ehandle) };
            if !bf.is_null() {
                let cur_flags =
                    unsafe { *(bf.cast::<u8>().add(sync.solid_flags_entity_offset) as *const u16) };
                let collision =
                    unsafe { bf.cast::<u8>().add(sync.collision_offset).cast::<c_void>() };
                unsafe {
                    set_solid_flags(collision, i32::from(cur_flags | FSOLID_NOT_SOLID));
                }
            }
        }
    }
}

/// Structurally resolves `server.dll` `CBaseAnimating` bone-cache invalidation and
/// `CDynamicProp` bone-follower rebuild routines via `ServerGameDLL005::InvalidateMdlCache`
/// and MSVC RTTI `CompleteObjectLocator` vtable discovery (zero hardcoded RVAs).
unsafe fn resolve_server_anim_introspection() -> Option<ServerAnimIntrospection> {
    let server_bounds = unsafe { query_pe32_image_bounds("server.dll") }?;
    let bounds32 = (server_bounds.0 as u32, server_bounds.1 as u32);
    let server_game_dll = unsafe {
        query_interface_raw(
            "server.dll",
            &[
                c"ServerGameDLL005",
                c"ServerGameDLL004",
                c"ServerGameDLL006",
            ],
        )
    }?;

    let inv_fn = unsafe { vtable_fn(server_game_dll, SERVER_SLOT_INVALIDATE_MDL_CACHE) } as usize;
    if !addr_in_bounds(inv_fn, 0x60, server_bounds) {
        return None;
    }
    let inv_code = unsafe { core::slice::from_raw_parts(inv_fn as *const u8, 0x60) };
    let inv = decode_server_invalidate_mdl_cache(inv_fn as u32, inv_code, bounds32)?;

    let ent_vft = unsafe {
        verify_rtti_type_descriptor(
            inv.cbase_entity_rtti_va as usize,
            b".?AVCBaseEntity@@\0",
            server_bounds,
        )
    }?;
    let anim_vft = unsafe {
        verify_rtti_type_descriptor(
            inv.cbase_animating_rtti_va as usize,
            b".?AVCBaseAnimating@@\0",
            server_bounds,
        )
    }?;
    if ent_vft != anim_vft {
        return None;
    }

    let data_sections = unsafe { query_pe32_data_sections("server.dll") }?;
    let cdynamic_prop_rtti_va =
        unsafe { find_rtti_type_descriptor(&data_sections, ent_vft, b".?AVCDynamicProp@@\0") }?;

    let anim_vtable = unsafe {
        find_primary_vtable_by_rtti(
            &data_sections,
            inv.cbase_animating_rtti_va as usize,
            SERVER_ANIMATING_SLOT_SET_MODEL + 1,
            server_bounds,
        )
    }?;
    let prop_vtable = unsafe {
        find_primary_vtable_by_rtti(
            &data_sections,
            cdynamic_prop_rtti_va,
            SERVER_DYNAMIC_PROP_SLOT_CREATE_VPHYSICS + 1,
            server_bounds,
        )
    }?;

    let set_model_fn = unsafe { *anim_vtable.add(SERVER_ANIMATING_SLOT_SET_MODEL) } as usize;
    if !addr_in_bounds(set_model_fn, 0x120, server_bounds) {
        return None;
    }
    let set_model_code = unsafe { core::slice::from_raw_parts(set_model_fn as *const u8, 0x120) };
    let bc = decode_set_model_bone_cache_destroy(set_model_fn as u32, set_model_code, bounds32)?;

    let upd_remove_fn =
        unsafe { *prop_vtable.add(SERVER_DYNAMIC_PROP_SLOT_UPDATE_ON_REMOVE) } as usize;
    let create_vphys_fn =
        unsafe { *prop_vtable.add(SERVER_DYNAMIC_PROP_SLOT_CREATE_VPHYSICS) } as usize;
    if !addr_in_bounds(upd_remove_fn, 0x28, server_bounds)
        || !addr_in_bounds(create_vphys_fn, 0xE0, server_bounds)
    {
        return None;
    }
    let upd_remove_code = unsafe { core::slice::from_raw_parts(upd_remove_fn as *const u8, 0x28) };
    let create_vphys_code =
        unsafe { core::slice::from_raw_parts(create_vphys_fn as *const u8, 0xE0) };
    let bf = decode_dynamic_prop_bone_followers(
        upd_remove_fn as u32,
        upd_remove_code,
        create_vphys_fn as u32,
        create_vphys_code,
        bounds32,
    )?;

    let create_bf_addr = bf.create_bone_followers_va as usize;
    if !addr_in_bounds(create_bf_addr, 0x20, server_bounds) {
        return None;
    }
    let create_bf_code = unsafe { core::slice::from_raw_parts(create_bf_addr as *const u8, 0x20) };
    if !verify_create_bone_followers_prologue(create_bf_code, bf.bone_follower_mgr_offset) {
        return None;
    }

    Some(ServerAnimIntrospection {
        g_ent_list: inv.g_ent_list_va as usize as *mut c_void,
        next_ent_fn: unsafe {
            core::mem::transmute::<usize, ServerNextEntFn>(inv.next_ent_va as usize)
        },
        rt_dynamic_cast_fn: unsafe {
            core::mem::transmute::<usize, RtDynamicCastFn>(inv.rt_dynamic_cast_va as usize)
        },
        cbase_entity_rtti: inv.cbase_entity_rtti_va as usize as *const c_void,
        cbase_animating_rtti: inv.cbase_animating_rtti_va as usize as *const c_void,
        cdynamic_prop_rtti: cdynamic_prop_rtti_va as *const c_void,
        bone_cache_handle_offset: bc.bone_cache_handle_offset,
        studio_destroy_bone_cache_fn: unsafe {
            core::mem::transmute::<usize, StudioDestroyBoneCacheFn>(
                bc.studio_destroy_bone_cache_va as usize,
            )
        },
        bone_follower_mgr_offset: bf.bone_follower_mgr_offset,
        destroy_bone_followers_fn: unsafe {
            core::mem::transmute::<usize, ServerThiscallVoidFn>(
                bf.destroy_bone_followers_va as usize,
            )
        },
        create_bone_followers_fn: unsafe {
            core::mem::transmute::<usize, ServerThiscallVoidFn>(
                bf.create_bone_followers_va as usize,
            )
        },
        solid_sync: bf.solid_sync,
    })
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
    engine_bounds: Option<(usize, usize)>,
    pure_whitelist: Option<PureWhitelistIntrospection>,
    fs_whitelist_ptr_verified: bool,
    net_messages_offset: Option<usize>,
    server_anim: Option<ServerAnimIntrospection>,
    acp_short_aliases_by_key: HashMap<String, Vec<Vec<u8>>>,
    long_path_by_short_lower: HashMap<String, String>,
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
        let engine_bounds = unsafe { query_pe32_image_bounds("engine.dll") };
        let pure_whitelist = engine_bounds.and_then(|bounds| unsafe {
            resolve_pure_whitelist_introspection(engine_client, cvar, bounds)
        });
        let fs_whitelist_ptr_verified = unsafe { verify_fs_whitelist_ptr_layout(file_system) };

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
                engine_bounds,
                pure_whitelist,
                fs_whitelist_ptr_verified,
                net_messages_offset: None,
                server_anim: None,
                acp_short_aliases_by_key: HashMap::new(),
                long_path_by_short_lower: HashMap::new(),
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

    fn record_short_path_alias(&mut self, long_path: &str, short_cstr: &[u8]) {
        let key = vpk_match_key(long_path);
        if key.is_empty() || short_cstr.is_empty() {
            return;
        }
        let short_utf8 = normalize_win_path(&acp_bytes_to_utf8(short_cstr));
        if !short_utf8.is_empty() {
            self.long_path_by_short_lower
                .insert(short_utf8.to_lowercase(), normalize_win_path(long_path));
        }
        let entry = self.acp_short_aliases_by_key.entry(key).or_default();
        if !entry
            .iter()
            .any(|existing| existing.as_slice() == short_cstr)
        {
            entry.push(short_cstr.to_vec());
        }
    }

    fn query_mounted_vpks(&mut self) -> Vec<String> {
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
                    let raw_len = elem.actual_length as usize;
                    let mut raw_cstr = Vec::with_capacity(raw_len + 1);
                    let raw_slice = unsafe { core::slice::from_raw_parts(elem.p_memory, raw_len) };
                    let nul_pos = raw_slice.iter().position(|&b| b == 0).unwrap_or(raw_len);
                    raw_cstr.extend_from_slice(&raw_slice[..nul_pos]);
                    raw_cstr.push(0);

                    let s = acp_bytes_to_utf8(&raw_cstr);
                    let norm = normalize_win_path(&s);
                    if !norm.is_empty() {
                        let resolved = if norm.contains('~') {
                            try_long_path_utf8(&norm)
                                .map(|lp| normalize_win_path(&lp))
                                .or_else(|| {
                                    self.long_path_by_short_lower
                                        .get(&norm.to_lowercase())
                                        .cloned()
                                })
                        } else {
                            None
                        };
                        if let Some(long_norm) = resolved {
                            self.record_short_path_alias(&long_norm, &raw_cstr);
                            out.push(long_norm);
                        } else {
                            out.push(norm);
                        }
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

    fn query_sv_pure_level(&self, is_connected: bool) -> u8 {
        if !is_connected {
            return 0;
        }
        if let Some(ref pw) = self.pure_whitelist {
            let cl = unsafe { (pw.get_base_local_client_fn)() };
            if !cl.is_null() {
                let whitelist_ptr = unsafe {
                    *(cl.cast::<u8>().add(pw.whitelist_ptr_offset) as *const *const c_void)
                };
                if !whitelist_ptr.is_null() {
                    let fully_pure = unsafe { (pw.is_in_fully_pure_mode_fn)(whitelist_ptr) };
                    return if fully_pure { 2 } else { 1 };
                }
                return 0;
            }
        }
        if self.fs_whitelist_ptr_verified && !self.file_system.is_null() {
            let fs_wl = unsafe {
                *(self.file_system.cast::<u8>().add(FS_WHITELIST_PTR_OFFSET)
                    as *const *const c_void)
            };
            if !fs_wl.is_null() {
                return 1;
            }
        }
        0
    }

    unsafe fn resolve_netchan_messages_offset(&mut self, net_chan: *mut c_void) -> Option<usize> {
        if let Some(cached) = self.net_messages_offset {
            return Some(cached);
        }
        let resolved = (|| {
            let bounds = self.engine_bounds?;
            if !is_readable_range(net_chan as usize, 4) {
                return None;
            }
            let reg_fn = unsafe { vtable_fn(net_chan, NETCHAN_SLOT_REGISTER_MESSAGE) } as usize;
            if !addr_in_bounds(reg_fn, 0x60, bounds) {
                return None;
            }
            for off in 0..0x5Ausize {
                let p = (reg_fn + off) as *const u8;
                // `lea ecx, [ebx + disp32]` (`8D 8B <disp32>`, `engine.dll+0x1BA36E` -> `0x4210`)
                if unsafe { *p == 0x8D && *p.add(1) == 0x8B } {
                    let disp =
                        unsafe { core::ptr::read_unaligned(p.add(2).cast::<u32>()) } as usize;
                    if (0x100..=0x10_000).contains(&disp) && disp.is_multiple_of(4) {
                        return Some(disp);
                    }
                }
            }
            None
        })();
        if let Some(val) = resolved {
            self.net_messages_offset = Some(val);
        }
        resolved
    }

    /// Reads the active server's `(m_bIsVanilla, m_szModeName)` directly from the live
    /// `SVC_ServerInfo` instance registered in `CNetChan::m_NetMessages` (works both on initial
    /// map connect and when attaching mid-match on dedicated or local listen servers).
    fn query_server_info(&mut self, is_connected: bool) -> (bool, String) {
        if !is_connected || self.engine_client.is_null() {
            return (false, String::new());
        }
        unsafe {
            let raw_fn = vtable_fn(self.engine_client, ENGINE_SLOT_GET_NET_CHANNEL_INFO);
            if raw_fn.is_null() {
                return (false, String::new());
            }
            let get_net_chan: EngineGetNetChannelInfoFn = core::mem::transmute(raw_fn);
            let net_chan = get_net_chan(self.engine_client);
            if net_chan.is_null() {
                return (false, String::new());
            }
            let Some(vec_off) = self.resolve_netchan_messages_offset(net_chan) else {
                return (false, String::new());
            };
            let vec_ref = &*(net_chan.cast::<u8>().add(vec_off) as *const CUtlVectorPtr);
            if vec_ref.p_memory.is_null()
                || vec_ref.size <= 0
                || vec_ref.size > 64
                || vec_ref.alloc_count < vec_ref.size
            {
                return (false, String::new());
            }

            let count = vec_ref.size as usize;
            for idx in 0..count {
                let msg = *vec_ref.p_memory.add(idx);
                if msg.is_null() {
                    continue;
                }
                let msg_vtable = *(msg as *const *const *const c_void);
                if msg_vtable.is_null() {
                    continue;
                }
                let get_type_raw = *msg_vtable.add(NETMSG_SLOT_GET_TYPE);
                if get_type_raw.is_null() {
                    continue;
                }
                let get_type: NetMsgGetIntFn = core::mem::transmute(get_type_raw);
                if get_type(msg) != SVC_SERVER_INFO_TYPE {
                    continue;
                }

                let get_size_raw = *msg_vtable.add(NETMSG_SLOT_GET_SIZE);
                if get_size_raw.is_null() {
                    continue;
                }
                let get_size: NetMsgGetIntFn = core::mem::transmute(get_size_raw);
                if get_size(msg) != SVC_SERVER_INFO_SIZE {
                    continue;
                }

                let get_name_raw = *msg_vtable.add(NETMSG_SLOT_GET_NAME);
                if get_name_raw.is_null() {
                    continue;
                }
                let get_name: NetMsgGetNameFn = core::mem::transmute(get_name_raw);
                let name_ptr = get_name(msg).cast::<u8>();
                let mut name_buf = [0u8; 32];
                let mut name_len = 0usize;
                if name_ptr.is_null() {
                    continue;
                }
                while name_len < name_buf.len() {
                    let addr = (name_ptr as usize).wrapping_add(name_len);
                    if !is_readable_range(addr, 1) {
                        break;
                    }
                    let b = *name_ptr.add(name_len);
                    if b == 0 {
                        break;
                    }
                    name_buf[name_len] = b;
                    name_len += 1;
                }
                if &name_buf[..name_len] != b"svc_ServerInfo" {
                    continue;
                }

                // Verify `SVC_ServerInfo::ReadFromBuffer` (`engine.dll+0x1D1E72..+0x1D1E8B`) has
                // populated the internal string buffer pointers on this connection.
                let mission_ptr =
                    *(msg.cast::<u8>().add(SVC_SERVER_INFO_MISSION_PTR_OFFSET) as *const usize);
                let mode_ptr =
                    *(msg.cast::<u8>().add(SVC_SERVER_INFO_MODE_PTR_OFFSET) as *const usize);
                let expected_mission =
                    (msg as usize).wrapping_add(SVC_SERVER_INFO_MISSION_BUF_OFFSET);
                let expected_mode = (msg as usize).wrapping_add(SVC_SERVER_INFO_MODE_BUF_OFFSET);
                if mission_ptr != expected_mission || mode_ptr != expected_mode {
                    return (false, String::new());
                }

                let is_vanilla = *msg.cast::<u8>().add(SVC_SERVER_INFO_IS_VANILLA_OFFSET) != 0;
                let mode_buf = core::slice::from_raw_parts(
                    msg.cast::<u8>().add(SVC_SERVER_INFO_MODE_BUF_OFFSET),
                    SVC_SERVER_INFO_STR_BUF_LEN,
                );
                let game_mode = acp_bytes_to_utf8(mode_buf).trim().to_string();
                return (is_vanilla, game_mode);
            }
        }
        (false, String::new())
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

    unsafe fn ensure_server_anim_introspection(&mut self) -> Option<ServerAnimIntrospection> {
        if let Some(cached) = self.server_anim {
            return Some(cached);
        }
        // Retry until `server.dll` finishes loading and RTTI introspection succeeds cleanly.
        let mod_w = wide_null("server.dll");
        if unsafe { GetModuleHandleW(mod_w.as_ptr()) }.is_null() {
            return None;
        }
        let resolved = unsafe { resolve_server_anim_introspection() };
        if let Some(val) = resolved {
            self.server_anim = Some(val);
        }
        resolved
    }

    /// Destroys stale server-side `CBoneCache` handles (`CBaseAnimating::m_boneCacheHandle`) and
    /// rebuilds `CDynamicProp::m_BoneFollowerManager` (`CBoneFollower` bone indices) on local/listen
    /// servers after `r_flushlod()` reloads `.mdl` headers (`39116.dmp` `vphysics.dll+0xF3B1C` fix).
    ///
    /// Why this is required:
    /// 1. `CServerGameDLL::InvalidateMdlCache` (`server.dll+0x0F29F0`) only frees `m_pStudioHdr`
    ///    (`+0x13D0`) without calling `Studio_DestroyBoneCache(m_boneCacheHandle)` (`+0x50C`).
    ///    `CBaseAnimating::GetBoneCache` (`+0x033060`) checks only `m_boneMask & 0x300` — NOT
    ///    `numbones` or `studiohdr_t` — so when swapping between two models with different bone
    ///    layouts (e.g. 56-bone Warden Tank -> 92-bone Mashu Tank where `bone[14]` changed from
    ///    `Head` `flags=0x1F00` to `R_Finger4` `flags=0x40400`), `SetupBones` skips `boneToWorld[14]`
    ///    and `CBoneCache::UpdateBones` copies uninitialized stack memory into the reused cache,
    ///    feeding `NaN` angles into `CBoneFollower::UpdateFollower` -> `vphysics.dll+0xF3B1C` crash.
    /// 2. `CDynamicProp::m_BoneFollowerManager` (`+0x1598`) caches resolved `boneIndex`es from the
    ///    previous `.mdl`; when swapping from a 92-bone model back to a 56-bone model, out-of-range
    ///    `boneIndex >= 56` causes `GetBoneTransform` (`+0x035068`) to return early without writing
    ///    its output `matrix3x4_t`, again feeding uninitialized stack `NaN`s into `vphysics`.
    unsafe fn refresh_server_animating_models(&mut self) {
        if !self.is_connected_call() {
            return;
        }
        let Some(sa) = (unsafe { self.ensure_server_anim_introspection() }) else {
            return;
        };

        // Pass 1: Invalidate every `CBaseAnimating::m_boneCacheHandle` in-place and collect
        // `CDynamicProp`s that currently own bone followers, without mutating `gEntList` mid-walk.
        let mut props_to_rebuild: Vec<(*mut c_void, bool)> = Vec::new();
        let mut cur = unsafe { (sa.next_ent_fn)(sa.g_ent_list, ptr::null_mut()) };
        for _ in 0..SERVER_MAX_ENT_WALK_STEPS {
            if cur.is_null() {
                break;
            }
            let anim = unsafe {
                (sa.rt_dynamic_cast_fn)(cur, 0, sa.cbase_entity_rtti, sa.cbase_animating_rtti, 0)
            };
            if !anim.is_null() {
                let cache_slot =
                    unsafe { anim.cast::<u8>().add(sa.bone_cache_handle_offset) as *mut u32 };
                let handle = unsafe { *cache_slot };
                if handle != 0 {
                    unsafe {
                        (sa.studio_destroy_bone_cache_fn)(handle);
                        *cache_slot = 0;
                    }
                }

                let prop = unsafe {
                    (sa.rt_dynamic_cast_fn)(cur, 0, sa.cbase_entity_rtti, sa.cdynamic_prop_rtti, 0)
                };
                if !prop.is_null() {
                    let mgr = unsafe { prop.cast::<u8>().add(sa.bone_follower_mgr_offset) };
                    let num_bones = unsafe { *(mgr as *const i32) };
                    if num_bones > 0 {
                        let not_solid =
                            unsafe { sa.any_follower_not_solid(mgr, num_bones as usize) };
                        props_to_rebuild.push((prop, not_solid));
                    }
                }
            }
            cur = unsafe { (sa.next_ent_fn)(sa.g_ent_list, cur) };
        }

        // Pass 2: Destroy old `CBoneFollower`s and re-resolve bone names against the reloaded
        // `CStudioHdr` via `CDynamicProp::CreateBoneFollowers` (avoiding `CreateVPhysics`, which
        // would misread the parent prop's own `FSOLID_NOT_SOLID` flag onto child followers).
        for (prop, followers_not_solid) in props_to_rebuild {
            let mgr = unsafe { prop.cast::<u8>().add(sa.bone_follower_mgr_offset) };
            unsafe {
                (sa.destroy_bone_followers_fn)(mgr.cast::<c_void>());
                (sa.create_bone_followers_fn)(prop);
                if followers_not_solid {
                    sa.apply_not_solid_to_followers(mgr);
                }
            }
        }
    }
}

impl EngineBackend for SourceEngineBackend {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn observe_lightweight(&mut self) -> LightweightSessionState {
        let is_connected = self.is_connected_call();
        let sv_pure_level = self.query_sv_pure_level(is_connected);
        let (server_vanilla_mode, _) = self.query_server_info(is_connected);
        LightweightSessionState {
            is_connected,
            is_in_game: self.is_in_game_call(),
            level_name_short: self.level_name_short_call(),
            sv_pure_level,
            server_vanilla_mode,
        }
    }

    fn observe(&mut self) -> EngineObservation {
        let is_connected = self.is_connected_call();
        let sv_pure_level = self.query_sv_pure_level(is_connected);
        let (server_vanilla_mode, game_mode) = self.query_server_info(is_connected);
        EngineObservation {
            is_connected,
            is_in_game: self.is_in_game_call(),
            level_name: self.level_name_call(),
            level_name_short: self.level_name_short_call(),
            mod_dir: self.query_mod_dir(),
            mounted_vpks: self.query_mounted_vpks(),
            sv_pure_level,
            server_vanilla_mode,
            game_mode,
        }
    }

    fn begin_filesystem_mutation(&mut self, lock_render_thread: bool) {
        unsafe {
            let finish_raw = vtable_fn(self.file_system, FS_SLOT_ASYNC_FINISH_ALL);
            let finish_fn: FsAsyncFinishAllFn = core::mem::transmute(finish_raw);
            finish_fn(self.file_system, 0);

            if !self.map_access_active {
                let begin_raw = vtable_fn(self.file_system, FS_SLOT_ASYNC_SUSPEND);
                let begin_fn: FsAsyncSuspendFn = core::mem::transmute(begin_raw);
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
                let end_raw = vtable_fn(self.file_system, FS_SLOT_ASYNC_RESUME);
                let end_fn: FsAsyncResumeFn = core::mem::transmute(end_raw);
                end_fn(self.file_system);
            }
        }
    }

    fn add_vpk_head(&mut self, path: &str) {
        let norm = canonicalize_engine_vpk_path(path);
        let Some((c_str, used_short)) = utf8_vpk_path_to_acp_cstring(&norm) else {
            return;
        };
        if used_short {
            self.record_short_path_alias(&norm, &c_str);
        }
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
        let Some((c_str, used_short)) = utf8_vpk_path_to_acp_cstring(&norm) else {
            return;
        };
        if used_short {
            self.record_short_path_alias(&norm, &c_str);
        }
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
        let raw_fn = unsafe { vtable_fn(self.file_system, FS_SLOT_REMOVE_VPK_FILE) };
        let remove_vpk: FsRemoveVpkFileFn = unsafe { core::mem::transmute(raw_fn) };

        let mut candidates: Vec<Vec<u8>> = Vec::new();
        if let Some(c_str) = utf8_to_acp_cstring(path) {
            candidates.push(c_str);
        }
        let canon = canonicalize_engine_vpk_path(path);
        if canon != path {
            if let Some(c_str) = utf8_to_acp_cstring(&canon) {
                if !candidates.iter().any(|c| c == &c_str) {
                    candidates.push(c_str);
                }
            }
        }
        let key = vpk_match_key(path);
        if let Some(aliases) = self.acp_short_aliases_by_key.get(&key) {
            for alias in aliases {
                if !candidates.iter().any(|c| c == alias) {
                    candidates.push(alias.clone());
                }
            }
        }

        for c_str in candidates {
            unsafe {
                remove_vpk(self.file_system, c_str.as_ptr().cast::<c_char>());
            }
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

            // 2c. Destroy stale server `CBaseAnimating::m_boneCacheHandle`s and rebuild
            //     `CDynamicProp::m_BoneFollowerManager` bone indices on local/listen servers so
            //     reloaded models with shifted bone indices/counts never feed `NaN` into `vphysics`!
            self.refresh_server_animating_models();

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

    fn can_encode_vpk_path(&self, path: &str) -> bool {
        utf8_to_acp_cstring(&canonicalize_engine_vpk_path(path)).is_some()
    }
}
