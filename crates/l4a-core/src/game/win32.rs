use super::pe_exports::find_pe32_export_rva;
use super::{DiscoveredGameProcess, GameHookBridge};
use crate::error::CoreError;
use l4a_logging::process::CommandAudit;
use l4a_protocol::{
    has_insecure_launch_flag, hook_failed_event_name, hook_pipe_name, hook_ready_event_name,
    hook_unhook_event_name, HookRpcRequest, HookRpcResponse, HookRuntimeSnapshot,
    HotplugApplyOptions, HotplugMapState, HotplugReloadHints, HotplugSyncReport,
    HOOK_PROTOCOL_VERSION, HOOK_UNHOOK_EXPORT_NAME,
};
use std::ffi::c_void;
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_BAD_LENGTH, ERROR_BROKEN_PIPE,
    ERROR_HANDLE_EOF, ERROR_INVALID_PARAMETER, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING,
    ERROR_MORE_DATA, ERROR_NO_MORE_FILES, ERROR_PARTIAL_COPY, ERROR_PIPE_BUSY, FILETIME,
    GENERIC_READ, GENERIC_WRITE, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, SECURITY_ANONYMOUS,
    SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
    MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateRemoteThread, GetExitCodeThread, GetProcessTimes, IsWow64Process,
    OpenEventW, OpenProcess, QueryFullProcessImageNameW, ResetEvent, SetEvent, WaitForSingleObject,
    EVENT_MODIFY_STATE, PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetClassNameW, GetWindowThreadProcessId,
};

const SYNCHRONIZE: u32 = 0x0010_0000;

const PREREQUISITE_MODULES: &[&str] = &[
    "engine.dll",
    "client.dll",
    "filesystem_stdio.dll",
    "materialsystem.dll",
    "vstdlib.dll",
    "tier0.dll",
    "inputsystem.dll",
];

const MAX_PIPE_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const PROCESS_WOW64_INFORMATION_CLASS: i32 = 26;

type NtQueryInformationProcessFn = unsafe extern "system" fn(
    process_handle: HANDLE,
    process_information_class: i32,
    process_information: *mut c_void,
    process_information_length: u32,
    return_length: *mut u32,
) -> i32;

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModulePresence {
    Present { base: usize, size: u32 },
    Absent,
    Unknown,
}

const STARTUP_TOOLHELP_QUIET_WINDOW: Duration = Duration::from_secs(3);
const TOOLHELP_FALLBACK_INTERVAL: Duration = Duration::from_secs(5);
const STAGED_DLL_CACHE_TTL: Duration = Duration::from_secs(5);

struct ProbeCacheState {
    started_at: Instant,
    last_toolhelp_probe_at: Option<Instant>,
    last_seen_pid: Option<(u32, Option<String>, u64)>,
    cached_insecure: Option<(u32, u64, InsecureProbe)>,
    cached_modules_ready: Option<(u32, u64)>,
    staged_dll_cache: Option<(Instant, Option<PathBuf>)>,
}

pub struct WindowsGameHookBridge {
    exe_dir: PathBuf,
    hook_cache_dir: PathBuf,
    probe_cache: Mutex<ProbeCacheState>,
}

impl WindowsGameHookBridge {
    pub fn new(exe_dir: PathBuf, hook_cache_dir: PathBuf) -> Self {
        Self {
            exe_dir,
            hook_cache_dir,
            probe_cache: Mutex::new(ProbeCacheState {
                started_at: Instant::now(),
                last_toolhelp_probe_at: None,
                last_seen_pid: None,
                cached_insecure: None,
                cached_modules_ready: None,
                staged_dll_cache: None,
            }),
        }
    }

    fn probe_wow64_insecure_cached(&self, pid: u32, creation_time: u64) -> InsecureProbe {
        if creation_time != 0 {
            let guard = self.probe_cache.lock().unwrap();
            if let Some((c_pid, c_time, res)) = guard.cached_insecure {
                if c_pid == pid && c_time == creation_time {
                    return res;
                }
            }
        }
        let probed = probe_wow64_insecure_flag(pid);
        if creation_time != 0 && !matches!(probed, InsecureProbe::Unreadable) {
            self.probe_cache.lock().unwrap().cached_insecure = Some((pid, creation_time, probed));
        }
        probed
    }

    fn are_modules_ready_cached(
        &self,
        pid: u32,
        creation_time: u64,
        has_known_valve_window: bool,
    ) -> bool {
        let already_cached = creation_time != 0
            && self
                .probe_cache
                .lock()
                .unwrap()
                .cached_modules_ready
                .is_some_and(|(c_pid, c_time)| c_pid == pid && c_time == creation_time);
        if already_cached {
            return has_known_valve_window || has_valve001_window(pid);
        }
        let modules_ok = are_prerequisite_modules_loaded(pid);
        if modules_ok && creation_time != 0 {
            self.probe_cache.lock().unwrap().cached_modules_ready = Some((pid, creation_time));
        }
        modules_ok && (has_known_valve_window || has_valve001_window(pid))
    }

    fn record_last_seen_pid(&self, pid: u32, exe_path: Option<String>, creation_time: u64) {
        if creation_time != 0 {
            self.probe_cache.lock().unwrap().last_seen_pid = Some((pid, exe_path, creation_time));
        }
    }

    fn check_last_seen_pid_alive(&self) -> Option<(u32, Option<String>, u64)> {
        let cached = self.probe_cache.lock().unwrap().last_seen_pid.clone()?;
        let (pid, cached_exe, expected_creation_time) = cached;
        if let Some((is_wow64, exe_path, creation_time)) = query_process_exe_and_wow64(pid) {
            if is_wow64 && creation_time == expected_creation_time {
                return Some((pid, exe_path.or(cached_exe), creation_time));
            }
        }
        let mut guard = self.probe_cache.lock().unwrap();
        if guard
            .last_seen_pid
            .as_ref()
            .is_some_and(|(p, _, t)| *p == pid && *t == expected_creation_time)
        {
            guard.last_seen_pid = None;
        }
        None
    }

    fn should_run_toolhelp_fallback(&self, allow_immediate: bool) -> bool {
        let mut guard = self.probe_cache.lock().unwrap();
        if allow_immediate {
            guard.last_toolhelp_probe_at = Some(Instant::now());
            return true;
        }
        if guard.started_at.elapsed() < STARTUP_TOOLHELP_QUIET_WINDOW {
            return false;
        }
        if guard
            .last_toolhelp_probe_at
            .is_some_and(|t| t.elapsed() < TOOLHELP_FALLBACK_INTERVAL)
        {
            return false;
        }
        guard.last_toolhelp_probe_at = Some(Instant::now());
        true
    }

    fn classify_candidate(
        &self,
        pid: u32,
        exe_path: Option<String>,
        creation_time: u64,
        has_known_valve_window: bool,
        inspect_hotplug: bool,
    ) -> Option<DiscoveredGameProcess> {
        self.record_last_seen_pid(pid, exe_path.clone(), creation_time);
        if !inspect_hotplug {
            return Some(DiscoveredGameProcess::SecuredInstance { pid, exe_path });
        }
        match self.probe_wow64_insecure_cached(pid, creation_time) {
            InsecureProbe::ConfirmedInsecure => {
                let engine_ready =
                    self.are_modules_ready_cached(pid, creation_time, has_known_valve_window);
                Some(DiscoveredGameProcess::InsecureInstance {
                    pid,
                    exe_path,
                    engine_ready,
                })
            }
            InsecureProbe::MissingFlag => {
                Some(DiscoveredGameProcess::SecuredInstance { pid, exe_path })
            }
            InsecureProbe::AccessDenied => {
                Some(DiscoveredGameProcess::ElevationRequired { pid, exe_path })
            }
            InsecureProbe::Unreadable => None,
        }
    }

    fn probe_process_internal(
        &self,
        inspect_hotplug: bool,
        allow_immediate_toolhelp: bool,
    ) -> DiscoveredGameProcess {
        if let Some((pid, exe_path, creation_time)) = find_l4d2_via_valve_window() {
            if let Some(found) =
                self.classify_candidate(pid, exe_path, creation_time, true, inspect_hotplug)
            {
                return found;
            }
        }

        if let Some((pid, exe_path, creation_time)) = self.check_last_seen_pid_alive() {
            if let Some(found) =
                self.classify_candidate(pid, exe_path, creation_time, false, inspect_hotplug)
            {
                return found;
            }
        }

        if !self.should_run_toolhelp_fallback(allow_immediate_toolhelp) {
            return DiscoveredGameProcess::NotRunning;
        }

        let mut fallback = DiscoveredGameProcess::NotRunning;
        for pid in enumerate_l4d2_pids() {
            let (is_wow64, exe_path, creation_time) = match query_process_exe_and_wow64_result(pid)
            {
                Ok(info) => info,
                Err(true) => {
                    if matches!(fallback, DiscoveredGameProcess::NotRunning) {
                        fallback = DiscoveredGameProcess::ElevationRequired {
                            pid,
                            exe_path: None,
                        };
                    }
                    continue;
                }
                Err(false) => continue,
            };
            if !is_wow64 {
                continue;
            }
            match self.classify_candidate(pid, exe_path, creation_time, false, inspect_hotplug) {
                Some(inst @ DiscoveredGameProcess::InsecureInstance { .. }) => return inst,
                Some(inst @ DiscoveredGameProcess::SecuredInstance { .. }) => fallback = inst,
                Some(inst @ DiscoveredGameProcess::ElevationRequired { .. }) => {
                    if matches!(fallback, DiscoveredGameProcess::NotRunning) {
                        fallback = inst;
                    }
                }
                _ => {}
            }
        }
        fallback
    }

    fn prune_stale_cached_hook_dlls(&self, keep_pid: Option<u32>) {
        let Ok(entries) = fs::read_dir(&self.hook_cache_dir) else {
            return;
        };
        let active_pids = enumerate_l4d2_pids();
        for entry in entries.flatten() {
            let Ok(file_name) = entry.file_name().into_string() else {
                continue;
            };
            let lower = file_name.to_ascii_lowercase();
            let Some(pid_str) = lower
                .strip_prefix("l4a_game_hook_")
                .and_then(|s| s.strip_suffix(".dll"))
            else {
                continue;
            };
            let Ok(cached_pid) = pid_str.parse::<u32>() else {
                continue;
            };
            if keep_pid == Some(cached_pid) || active_pids.contains(&cached_pid) {
                continue;
            }
            let _ = fs::remove_file(entry.path());
        }
    }

    fn resolve_hook_dll_source(&self) -> Option<PathBuf> {
        let staged = self.exe_dir.join("hook").join("l4a-game-hook.dll");
        if staged.is_file() {
            return Some(staged);
        }

        // 开发态回退：支持 `cargo run` / `tauri dev` 直接读取工作区编译出的 32 位 DLL
        for ancestor in self.exe_dir.ancestors().take(5) {
            for rel in [
                "src-tauri/target/game-hook/i686-pc-windows-msvc/release/l4a_game_hook.dll",
                "src-tauri/target/game-hook/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
                "target/i686-pc-windows-msvc/release/l4a_game_hook.dll",
                "target/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
                "target/i686-pc-windows-gnu/release/l4a_game_hook.dll",
                "target/i686-pc-windows-gnu/debug/l4a_game_hook.dll",
            ] {
                let candidate = ancestor.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        if let Ok(cwd) = std::env::current_dir() {
            for ancestor in cwd.ancestors().take(3) {
                for rel in [
                    "src-tauri/target/game-hook/i686-pc-windows-msvc/release/l4a_game_hook.dll",
                    "src-tauri/target/game-hook/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
                    "target/i686-pc-windows-msvc/release/l4a_game_hook.dll",
                    "target/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
                ] {
                    let candidate = ancestor.join(rel);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }

        None
    }

    fn resolve_hook_dll_source_cached(&self, force_refresh: bool) -> Option<PathBuf> {
        if !force_refresh {
            let guard = self.probe_cache.lock().unwrap();
            if let Some((checked_at, ref cached)) = guard.staged_dll_cache {
                if checked_at.elapsed() < STAGED_DLL_CACHE_TTL {
                    return cached.clone();
                }
            }
        }
        let resolved = self.resolve_hook_dll_source();
        self.probe_cache.lock().unwrap().staged_dll_cache =
            Some((Instant::now(), resolved.clone()));
        resolved
    }

    fn runtime_dll_path(&self, pid: u32) -> PathBuf {
        self.hook_cache_dir.join(format!("l4a_game_hook_{pid}.dll"))
    }
}

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn query_process_exe_and_wow64(pid: u32) -> Option<(bool, Option<String>, u64)> {
    query_process_exe_and_wow64_result(pid).ok()
}

fn query_process_exe_and_wow64_result(pid: u32) -> Result<(bool, Option<String>, u64), bool> {
    unsafe {
        let h_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h_proc.is_null() {
            return Err(GetLastError() == ERROR_ACCESS_DENIED);
        }
        let _guard = HandleGuard(h_proc);
        query_process_info_from_handle(h_proc).ok_or(false)
    }
}

unsafe fn query_process_info_from_handle(h_proc: HANDLE) -> Option<(bool, Option<String>, u64)> {
    unsafe {
        let mut wow64: BOOL = 0;
        if IsWow64Process(h_proc, &mut wow64) == 0 {
            return None;
        }

        let mut path_buf = vec![0u16; 1024];
        let mut size = path_buf.len() as u32;
        let exe_path = if QueryFullProcessImageNameW(h_proc, 0, path_buf.as_mut_ptr(), &mut size)
            != 0
            && size > 0
        {
            Some(String::from_utf16_lossy(&path_buf[..size as usize]))
        } else {
            None
        };

        let mut create_ft: FILETIME = zeroed();
        let mut exit_ft: FILETIME = zeroed();
        let mut kernel_ft: FILETIME = zeroed();
        let mut user_ft: FILETIME = zeroed();
        let creation_time = if GetProcessTimes(
            h_proc,
            &mut create_ft,
            &mut exit_ft,
            &mut kernel_ft,
            &mut user_ft,
        ) != 0
        {
            if exit_ft.dwLowDateTime != 0 || exit_ft.dwHighDateTime != 0 {
                return None;
            }
            ((create_ft.dwHighDateTime as u64) << 32) | (create_ft.dwLowDateTime as u64)
        } else {
            0
        };

        Some((wow64 != 0, exe_path, creation_time))
    }
}

unsafe fn verify_target_l4d2_process_handle(
    h_proc: HANDLE,
    expected_creation_time: Option<u64>,
    require_insecure: bool,
) -> bool {
    let Some((is_wow64, exe_path, creation_time)) =
        (unsafe { query_process_info_from_handle(h_proc) })
    else {
        return false;
    };
    if !is_wow64 {
        return false;
    }
    let is_l4d2 = exe_path.as_deref().is_some_and(|p| {
        Path::new(p)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("left4dead2.exe"))
    });
    if !is_l4d2 {
        return false;
    }
    if let Some(expected_time) = expected_creation_time.filter(|&t| t != 0) {
        if creation_time != expected_time {
            return false;
        }
    }
    if require_insecure {
        return unsafe {
            probe_wow64_insecure_flag_on_handle(h_proc) == InsecureProbe::ConfirmedInsecure
        };
    }
    true
}

fn find_l4d2_via_valve_window() -> Option<(u32, Option<String>, u64)> {
    let class_wide = to_wide_nul("Valve001");
    let mut hwnd: HWND = null_mut();
    for _ in 0..16 {
        hwnd = unsafe { FindWindowExW(null_mut(), hwnd, class_wide.as_ptr(), null()) };
        if hwnd.is_null() {
            break;
        }
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            continue;
        }
        let Some((is_wow64, exe_path, creation_time)) = query_process_exe_and_wow64(pid) else {
            continue;
        };
        if !is_wow64 {
            continue;
        }
        let is_l4d2 = exe_path.as_deref().is_some_and(|p| {
            Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("left4dead2.exe"))
        });
        if is_l4d2 {
            return Some((pid, exe_path, creation_time));
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsecureProbe {
    ConfirmedInsecure,
    MissingFlag,
    AccessDenied,
    Unreadable,
}

/// 通过 `NtQueryInformationProcess(ProcessWow64Information = 26)` 读取 32 位目标进程的 `PEB32`
/// 命令行，严格按参数边界校验 `-insecure` 启动标志。
fn probe_wow64_insecure_flag(pid: u32) -> InsecureProbe {
    unsafe {
        let h_proc = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if h_proc.is_null() {
            return if GetLastError() == ERROR_ACCESS_DENIED {
                InsecureProbe::AccessDenied
            } else {
                InsecureProbe::Unreadable
            };
        }
        let _guard = HandleGuard(h_proc);
        probe_wow64_insecure_flag_on_handle(h_proc)
    }
}

unsafe fn probe_wow64_insecure_flag_on_handle(h_proc: HANDLE) -> InsecureProbe {
    unsafe {
        let ntdll = GetModuleHandleW(to_wide_nul("ntdll.dll").as_ptr());
        if ntdll.is_null() {
            return InsecureProbe::Unreadable;
        }
        let proc_addr = GetProcAddress(ntdll, c"NtQueryInformationProcess".as_ptr().cast());
        let Some(nt_query_fn) = proc_addr else {
            return InsecureProbe::Unreadable;
        };
        let nt_query: NtQueryInformationProcessFn = std::mem::transmute(nt_query_fn);

        let mut peb32_addr: usize = 0;
        let status = nt_query(
            h_proc,
            PROCESS_WOW64_INFORMATION_CLASS,
            (&mut peb32_addr as *mut usize).cast(),
            size_of::<usize>() as u32,
            null_mut(),
        );
        if status < 0 || peb32_addr == 0 {
            return InsecureProbe::Unreadable;
        }

        // PEB32 + 0x10 -> RTL_USER_PROCESS_PARAMETERS32* (u32)
        let mut proc_params32 = [0u8; 4];
        let mut bytes_read: usize = 0;
        if ReadProcessMemory(
            h_proc,
            (peb32_addr + 0x10) as *const c_void,
            proc_params32.as_mut_ptr().cast(),
            4,
            &mut bytes_read,
        ) == 0
            || bytes_read != 4
        {
            return InsecureProbe::Unreadable;
        }
        let params_addr = u32::from_le_bytes(proc_params32) as usize;
        if params_addr == 0 {
            return InsecureProbe::Unreadable;
        }

        // RTL_USER_PROCESS_PARAMETERS32 + 0x40 -> UNICODE_STRING32 { Length: u16, MaximumLength: u16, Buffer: u32 }
        let mut unicode_str = [0u8; 8];
        if ReadProcessMemory(
            h_proc,
            (params_addr + 0x40) as *const c_void,
            unicode_str.as_mut_ptr().cast(),
            8,
            &mut bytes_read,
        ) == 0
            || bytes_read != 8
        {
            return InsecureProbe::Unreadable;
        }
        let byte_len = u16::from_le_bytes([unicode_str[0], unicode_str[1]]) as usize;
        let buf_addr = u32::from_le_bytes([
            unicode_str[4],
            unicode_str[5],
            unicode_str[6],
            unicode_str[7],
        ]) as usize;
        if byte_len == 0 || buf_addr == 0 {
            return InsecureProbe::Unreadable;
        }

        let clamped_bytes = (byte_len & !1).min(65_536);
        let mut raw = vec![0u8; clamped_bytes];
        if ReadProcessMemory(
            h_proc,
            buf_addr as *const c_void,
            raw.as_mut_ptr().cast(),
            clamped_bytes,
            &mut bytes_read,
        ) == 0
            || bytes_read != clamped_bytes
        {
            return InsecureProbe::Unreadable;
        }

        let wide: Vec<u16> = (0..(clamped_bytes / 2))
            .map(|i| u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]))
            .collect();
        let cmdline = String::from_utf16_lossy(&wide);

        if has_insecure_launch_flag(&cmdline) {
            InsecureProbe::ConfirmedInsecure
        } else {
            InsecureProbe::MissingFlag
        }
    }
}

fn snapshot_modules_32(pid: u32) -> Option<Vec<(String, usize, u32)>> {
    for _ in 0..5 {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
            if snap == INVALID_HANDLE_VALUE || snap.is_null() {
                let err = GetLastError();
                if err == ERROR_BAD_LENGTH || err == ERROR_PARTIAL_COPY {
                    thread::sleep(Duration::from_millis(20));
                    continue;
                }
                return None;
            }
            let _guard = HandleGuard(snap);

            let mut entry: MODULEENTRY32W = zeroed();
            entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
            if Module32FirstW(snap, &mut entry) == 0 {
                return None;
            }

            let mut modules = Vec::new();
            loop {
                let name = wide_buf_to_string(&entry.szModule);
                modules.push((name, entry.modBaseAddr as usize, entry.modBaseSize));
                if Module32NextW(snap, &mut entry) == 0 {
                    if GetLastError() == ERROR_NO_MORE_FILES {
                        return Some(modules);
                    }
                    break;
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

fn query_module_presence(pid: u32, module_name: &str) -> ModulePresence {
    let Some(modules) = snapshot_modules_32(pid) else {
        return ModulePresence::Unknown;
    };
    for (name, base, size) in modules {
        if name.eq_ignore_ascii_case(module_name) {
            return ModulePresence::Present { base, size };
        }
    }
    ModulePresence::Absent
}

fn query_any_hook_module(pid: u32) -> ModulePresence {
    let Some(modules) = snapshot_modules_32(pid) else {
        return ModulePresence::Unknown;
    };
    for (name, base, size) in modules {
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("l4a_game_hook") || lower.starts_with("l4a-game-hook") {
            return ModulePresence::Present { base, size };
        }
    }
    ModulePresence::Absent
}

struct ValveWindowSearch {
    target_pid: u32,
    found: bool,
}

unsafe extern "system" fn enum_valve_window_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam as *mut ValveWindowSearch) };
    let mut win_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut win_pid);
    }
    if win_pid != ctx.target_pid {
        return 1;
    }
    let mut cls = [0u16; 32];
    let len = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32) };
    if len > 0 {
        let class_name = String::from_utf16_lossy(&cls[..len as usize]);
        if class_name.eq_ignore_ascii_case("Valve001") {
            ctx.found = true;
            return 0;
        }
    }
    1
}

fn has_valve001_window(pid: u32) -> bool {
    let mut search = ValveWindowSearch {
        target_pid: pid,
        found: false,
    };
    unsafe {
        EnumWindows(
            Some(enum_valve_window_cb),
            (&mut search as *mut ValveWindowSearch) as LPARAM,
        );
    }
    search.found
}

fn are_prerequisite_modules_loaded(pid: u32) -> bool {
    let Some(modules) = snapshot_modules_32(pid) else {
        return false;
    };
    PREREQUISITE_MODULES.iter().all(|req| {
        modules
            .iter()
            .any(|(name, _, _)| name.eq_ignore_ascii_case(req))
    })
}

fn is_engine_ready(pid: u32) -> bool {
    are_prerequisite_modules_loaded(pid) && has_valve001_window(pid)
}

fn enumerate_l4d2_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return pids;
        }
        let _guard = HandleGuard(snap);

        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) == 0 {
            return pids;
        }
        loop {
            let exe = wide_buf_to_string(&entry.szExeFile);
            if exe.eq_ignore_ascii_case("left4dead2.exe") {
                pids.push(entry.th32ProcessID);
            }
            if Process32NextW(snap, &mut entry) == 0 {
                break;
            }
        }
    }
    pids
}

fn resolve_remote_module_export(
    h_proc: HANDLE,
    module_base: usize,
    module_size: u32,
    export_name: &str,
) -> Option<usize> {
    let rva = find_pe32_export_rva(module_size, export_name, |rva, dst| unsafe {
        let mut read = 0usize;
        ReadProcessMemory(
            h_proc,
            (module_base + rva as usize) as *const c_void,
            dst.as_mut_ptr().cast(),
            dst.len(),
            &mut read,
        ) != 0
            && read == dst.len()
    })?;
    Some(module_base + rva as usize)
}

const PIPE_STATUS_IO_TIMEOUT_MS: u32 = 2_500;
const PIPE_SHUTDOWN_IO_TIMEOUT_MS: u32 = 1_500;
const PIPE_MUTATION_IO_TIMEOUT_MS: u32 = 50_000;

unsafe fn cancel_and_drain_client_overlapped(pipe: HANDLE, ov: &mut OVERLAPPED) {
    unsafe {
        let _ = CancelIoEx(pipe, ov);
        let mut dummy = 0u32;
        let _ = GetOverlappedResult(pipe, ov, &mut dummy, 1);
    }
}

unsafe fn wait_client_overlapped(
    pipe: HANDLE,
    ov: &mut OVERLAPPED,
    io_event: HANDLE,
    deadline: Instant,
    is_read: bool,
) -> Result<u32, CoreError> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            unsafe { cancel_and_drain_client_overlapped(pipe, ov) };
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "Hook pipe RPC I/O timed out",
            )));
        }

        let wait_ms = (deadline - now).as_millis().min(u32::MAX as u128).max(1) as u32;
        let rc = unsafe { WaitForSingleObject(io_event, wait_ms) };
        if rc == WAIT_OBJECT_0 {
            let mut transferred = 0u32;
            if unsafe { GetOverlappedResult(pipe, ov, &mut transferred, 0) } != 0 {
                return Ok(transferred);
            }
            let err = unsafe { GetLastError() };
            return match err {
                ERROR_IO_INCOMPLETE => continue,
                ERROR_MORE_DATA => Ok(transferred),
                ERROR_BROKEN_PIPE | ERROR_HANDLE_EOF if is_read => Ok(0),
                other => Err(CoreError::Io(io::Error::from_raw_os_error(other as i32))),
            };
        } else if rc == WAIT_TIMEOUT {
            unsafe { cancel_and_drain_client_overlapped(pipe, ov) };
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "Hook pipe RPC I/O timed out",
            )));
        } else {
            let err = unsafe { GetLastError() };
            unsafe { cancel_and_drain_client_overlapped(pipe, ov) };
            return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
        }
    }
}

fn send_pipe_rpc(
    pid: u32,
    request: &HookRpcRequest,
    connect_timeout_ms: u32,
    io_timeout_ms: u32,
) -> Result<HookRpcResponse, CoreError> {
    let pipe_name = hook_pipe_name(pid);
    send_pipe_rpc_internal(
        &pipe_name,
        Some(pid),
        request,
        connect_timeout_ms,
        io_timeout_ms,
    )
}

#[cfg(test)]
fn send_pipe_rpc_to_name(
    pipe_name: &str,
    request: &HookRpcRequest,
    connect_timeout_ms: u32,
    io_timeout_ms: u32,
) -> Result<HookRpcResponse, CoreError> {
    send_pipe_rpc_internal(pipe_name, None, request, connect_timeout_ms, io_timeout_ms)
}

fn send_pipe_rpc_internal(
    pipe_name: &str,
    expected_server_pid: Option<u32>,
    request: &HookRpcRequest,
    connect_timeout_ms: u32,
    io_timeout_ms: u32,
) -> Result<HookRpcResponse, CoreError> {
    let pipe_wide = to_wide_nul(pipe_name);
    let connect_deadline =
        Instant::now() + Duration::from_millis(connect_timeout_ms.max(20) as u64);

    let pipe_handle = loop {
        let handle = unsafe {
            CreateFileW(
                pipe_wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            let guard = HandleGuard(handle);
            if let Some(expected_pid) = expected_server_pid {
                let mut server_pid: u32 = 0;
                let ok = unsafe { GetNamedPipeServerProcessId(guard.0, &mut server_pid) };
                if ok == 0 || server_pid != expected_pid {
                    return Err(CoreError::Io(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!(
                            "Hook pipe server PID mismatch (expected {expected_pid}, got {server_pid})"
                        ),
                    )));
                }
            }
            break guard;
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_ACCESS_DENIED || Instant::now() >= connect_deadline {
            return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
        }
        if err == ERROR_PIPE_BUSY {
            unsafe {
                WaitNamedPipeW(pipe_wide.as_ptr(), 50);
            }
        } else {
            thread::sleep(Duration::from_millis(25));
        }
    };

    let raw_event = unsafe { CreateEventW(null(), 1, 0, null()) };
    if raw_event.is_null() {
        let err = unsafe { GetLastError() };
        return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
    }
    let io_event = HandleGuard(raw_event);
    let io_deadline = Instant::now() + Duration::from_millis(io_timeout_ms.max(50) as u64);

    let mut payload =
        serde_json::to_vec(request).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    payload.push(b'\n');

    let mut total_written = 0usize;
    while total_written < payload.len() {
        unsafe {
            let _ = ResetEvent(io_event.0);
        }
        let mut ov: OVERLAPPED = unsafe { zeroed() };
        ov.hEvent = io_event.0;
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                pipe_handle.0,
                payload[total_written..].as_ptr(),
                (payload.len() - total_written) as u32,
                &mut written,
                &mut ov,
            )
        };
        let actual = if ok != 0 {
            written
        } else {
            let err = unsafe { GetLastError() };
            if err != ERROR_IO_PENDING {
                return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
            }
            unsafe {
                wait_client_overlapped(pipe_handle.0, &mut ov, io_event.0, io_deadline, false)?
            }
        };
        if actual == 0 {
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::WriteZero,
                "Hook pipe write transferred 0 bytes",
            )));
        }
        total_written += actual as usize;
    }

    let mut response_bytes = Vec::with_capacity(512);
    let mut chunk = [0u8; 1024];
    loop {
        unsafe {
            let _ = ResetEvent(io_event.0);
        }
        let mut ov: OVERLAPPED = unsafe { zeroed() };
        ov.hEvent = io_event.0;
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                pipe_handle.0,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut read,
                &mut ov,
            )
        };
        let actual = if ok != 0 {
            read
        } else {
            let err = unsafe { GetLastError() };
            match err {
                ERROR_IO_PENDING => unsafe {
                    wait_client_overlapped(pipe_handle.0, &mut ov, io_event.0, io_deadline, true)?
                },
                ERROR_MORE_DATA => read,
                ERROR_BROKEN_PIPE | ERROR_HANDLE_EOF => 0,
                other => return Err(CoreError::Io(io::Error::from_raw_os_error(other as i32))),
            }
        };
        if actual == 0 {
            break;
        }
        let slice = &chunk[..actual as usize];
        if let Some(nl_pos) = slice.iter().position(|&b| b == b'\n') {
            response_bytes.extend_from_slice(&slice[..nl_pos]);
            break;
        }
        response_bytes.extend_from_slice(slice);
        if response_bytes.len() > MAX_PIPE_RESPONSE_BYTES {
            return Err(CoreError::InvalidInput(
                "Hook pipe response exceeded maximum size limit".into(),
            ));
        }
    }

    if response_bytes.is_empty() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Hook pipe closed before sending response",
        )));
    }

    let decoded: HookRpcResponse = serde_json::from_slice(&response_bytes)
        .map_err(|e| CoreError::InvalidInput(format!("Failed to parse hook RPC response: {e}")))?;

    if let HookRpcResponse::Error { code, message } = decoded {
        if code == "main_thread_timeout" {
            return Err(CoreError::Conflict("game.errors.hookTimeout".into()));
        }
        return Err(CoreError::Conflict(format!(
            "In-process hook RPC failed ({code}): {message}"
        )));
    }

    Ok(decoded)
}

fn is_event_handle_signaled(handle: Option<&HandleGuard>) -> bool {
    let Some(g) = handle else {
        return false;
    };
    unsafe { WaitForSingleObject(g.0, 0) == WAIT_OBJECT_0 }
}

fn create_or_open_manual_event(name: &str) -> Option<HandleGuard> {
    let wide = to_wide_nul(name);
    let h = unsafe { CreateEventW(null(), 1, 0, wide.as_ptr()) };
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(HandleGuard(h))
    }
}

fn is_named_event_signaled(name: &str) -> bool {
    let wide = to_wide_nul(name);
    unsafe {
        let h = OpenEventW(SYNCHRONIZE, 0, wide.as_ptr());
        if h.is_null() {
            return false;
        }
        let _guard = HandleGuard(h);
        WaitForSingleObject(h, 0) == WAIT_OBJECT_0
    }
}

fn signal_named_event(name: &str) -> bool {
    let wide = to_wide_nul(name);
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
        if h.is_null() {
            return false;
        }
        let _guard = HandleGuard(h);
        SetEvent(h) != 0
    }
}

fn reset_named_event(name: &str) {
    let wide = to_wide_nul(name);
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
        if !h.is_null() {
            let _guard = HandleGuard(h);
            let _ = ResetEvent(h);
        }
    }
}

impl GameHookBridge for WindowsGameHookBridge {
    fn is_hook_dll_staged(&self) -> bool {
        self.resolve_hook_dll_source_cached(false).is_some()
    }

    fn probe_process(&self) -> DiscoveredGameProcess {
        self.probe_process_internal(true, true)
    }

    fn probe_running_only(&self) -> DiscoveredGameProcess {
        self.probe_process_internal(false, true)
    }

    fn probe_process_for_monitor(&self, inspect_hotplug: bool) -> DiscoveredGameProcess {
        self.probe_process_internal(inspect_hotplug, false)
    }

    fn query_attached(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
        let Ok(HookRpcResponse::Status { snapshot }) = send_pipe_rpc(
            pid,
            &HookRpcRequest::GetStatus,
            500,
            PIPE_STATUS_IO_TIMEOUT_MS,
        ) else {
            return None;
        };
        (snapshot.protocol_version == HOOK_PROTOCOL_VERSION && snapshot.insecure_verified)
            .then_some(snapshot)
    }

    fn hook_is_present(&self, pid: u32) -> bool {
        matches!(query_any_hook_module(pid), ModulePresence::Present { .. })
    }

    fn ensure_attached(&self, pid: u32) -> Result<HookRuntimeSnapshot, CoreError> {
        // Hard safety gate: verify PEB32 command line explicitly contains `-insecure` before injection.
        match probe_wow64_insecure_flag(pid) {
            InsecureProbe::ConfirmedInsecure => {}
            InsecureProbe::MissingFlag => {
                return Err(CoreError::Unsupported(
                    "game.errors.insecureRequired".into(),
                ));
            }
            InsecureProbe::AccessDenied => {
                return Err(CoreError::Unsupported(
                    "game.errors.elevationRequired".into(),
                ));
            }
            InsecureProbe::Unreadable => {
                return Err(CoreError::Conflict("game.errors.processNotReady".into()));
            }
        }

        let expected_creation_time = query_process_exe_and_wow64(pid).map(|(_, _, t)| t);

        if let Ok(HookRpcResponse::Status { snapshot }) = send_pipe_rpc(
            pid,
            &HookRpcRequest::GetStatus,
            400,
            PIPE_STATUS_IO_TIMEOUT_MS,
        ) {
            if snapshot.pid == pid
                && snapshot.protocol_version == HOOK_PROTOCOL_VERSION
                && snapshot.insecure_verified
            {
                return Ok(snapshot);
            }
            tracing::info!(
                pid,
                old_version = snapshot.protocol_version,
                new_version = HOOK_PROTOCOL_VERSION,
                "Hook protocol version mismatch; detaching stale hook before reinjection"
            );
            self.detach_hook(pid)?;
        }

        if !is_engine_ready(pid) {
            return Err(CoreError::Conflict("game.errors.engineNotReady".into()));
        }

        let source_dll = self.resolve_hook_dll_source_cached(true).ok_or_else(|| {
            tracing::error!("Missing 32-bit hook module hook/l4a-game-hook.dll");
            CoreError::NotFound("game.errors.hookDllMissing".into())
        })?;

        fs::create_dir_all(&self.hook_cache_dir).map_err(|err| {
            tracing::error!(error = %err, "Failed to create hook cache directory");
            CoreError::Conflict("game.errors.hookAttachFailed".into())
        })?;
        self.prune_stale_cached_hook_dlls(Some(pid));
        let runtime_dll = self.runtime_dll_path(pid);
        let failed_name = hook_failed_event_name(pid);
        let ready_name = hook_ready_event_name(pid);
        let unhook_name = hook_unhook_event_name(pid);

        // Hold open handles to both lifecycle events across injection so their signaled state is
        // preserved by the kernel even if `l4a-game-hook.dll` fails self-check and unloads immediately.
        let failed_event_guard = create_or_open_manual_event(&failed_name);
        let ready_event_guard = create_or_open_manual_event(&ready_name);

        let mut presence = query_any_hook_module(pid);
        if matches!(presence, ModulePresence::Present { .. })
            && is_named_event_signaled(&unhook_name)
        {
            let settle_deadline = Instant::now() + Duration::from_millis(6_200);
            while Instant::now() < settle_deadline {
                presence = query_any_hook_module(pid);
                if !matches!(presence, ModulePresence::Present { .. }) {
                    break;
                }
                thread::sleep(Duration::from_millis(60));
            }
        }

        match presence {
            ModulePresence::Unknown => {
                tracing::warn!(
                    pid,
                    "Failed to enumerate 32-bit modules in Left 4 Dead 2; aborting injection"
                );
                return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
            }
            ModulePresence::Present { .. } => {
                if is_event_handle_signaled(failed_event_guard.as_ref())
                    || is_named_event_signaled(&failed_name)
                {
                    tracing::warn!(
                        pid,
                        "In-process hook is in fail-closed pass-through mode due to a vtable conflict"
                    );
                    return Err(CoreError::Conflict("game.errors.hookVtableConflict".into()));
                }
            }
            ModulePresence::Absent => {
                if let Some(ref fg) = failed_event_guard {
                    unsafe {
                        let _ = ResetEvent(fg.0);
                    }
                }
                if let Some(ref rg) = ready_event_guard {
                    unsafe {
                        let _ = ResetEvent(rg.0);
                    }
                }
                reset_named_event(&unhook_name);
                fs::copy(&source_dll, &runtime_dll).map_err(|err| {
                    tracing::error!(
                        pid,
                        src = %source_dll.display(),
                        dst = %runtime_dll.display(),
                        error = %err,
                        "Failed to stage per-PID hook DLL"
                    );
                    CoreError::Conflict("game.errors.hookAttachFailed".into())
                })?;

                let ModulePresence::Present {
                    base: kernel32_base,
                    size: kernel32_size,
                } = query_module_presence(pid, "kernel32.dll")
                else {
                    tracing::error!(
                        pid,
                        "Failed to locate 32-bit kernel32.dll in target process"
                    );
                    return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
                };

                unsafe {
                    let h_proc = OpenProcess(
                        PROCESS_CREATE_THREAD
                            | PROCESS_QUERY_INFORMATION
                            | PROCESS_VM_OPERATION
                            | PROCESS_VM_WRITE
                            | PROCESS_VM_READ,
                        0,
                        pid,
                    );
                    if h_proc.is_null() {
                        let err = GetLastError();
                        tracing::error!(
                            pid,
                            os_error = err,
                            "OpenProcess failed while attaching game hook"
                        );
                        return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
                    }
                    let _proc_guard = HandleGuard(h_proc);
                    if !verify_target_l4d2_process_handle(h_proc, expected_creation_time, true) {
                        tracing::warn!(
                            pid,
                            "Target process identity or -insecure flag changed before remote thread injection; aborting attach"
                        );
                        return Err(CoreError::Conflict("game.errors.processNotReady".into()));
                    }

                    let load_library_w = resolve_remote_module_export(
                        h_proc,
                        kernel32_base,
                        kernel32_size,
                        "LoadLibraryW",
                    )
                    .ok_or_else(|| {
                        tracing::error!(
                            pid,
                            "Failed to resolve 32-bit kernel32!LoadLibraryW export"
                        );
                        CoreError::Conflict("game.errors.hookAttachFailed".into())
                    })?;

                    let dll_wide = to_wide_nul(&runtime_dll.to_string_lossy());
                    let alloc_bytes = dll_wide.len() * size_of::<u16>();
                    let remote_buf = VirtualAllocEx(
                        h_proc,
                        null(),
                        alloc_bytes,
                        MEM_COMMIT | MEM_RESERVE,
                        PAGE_READWRITE,
                    );
                    if remote_buf.is_null() {
                        let err = GetLastError();
                        tracing::error!(
                            pid,
                            os_error = err,
                            "VirtualAllocEx failed in target process"
                        );
                        return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
                    }

                    let mut written = 0usize;
                    if WriteProcessMemory(
                        h_proc,
                        remote_buf,
                        dll_wide.as_ptr().cast(),
                        alloc_bytes,
                        &mut written,
                    ) == 0
                        || written != alloc_bytes
                    {
                        let err = GetLastError();
                        let _ = VirtualFreeEx(h_proc, remote_buf, 0, MEM_RELEASE);
                        tracing::error!(
                            pid,
                            os_error = err,
                            "WriteProcessMemory failed in target process"
                        );
                        return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
                    }

                    let start_routine: unsafe extern "system" fn(*mut c_void) -> u32 =
                        std::mem::transmute(load_library_w);
                    let h_thread = CreateRemoteThread(
                        h_proc,
                        null(),
                        0,
                        Some(start_routine),
                        remote_buf,
                        0,
                        null_mut(),
                    );
                    if h_thread.is_null() {
                        let err = GetLastError();
                        let _ = VirtualFreeEx(h_proc, remote_buf, 0, MEM_RELEASE);
                        tracing::error!(
                            pid,
                            os_error = err,
                            "CreateRemoteThread failed in target process"
                        );
                        return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
                    }
                    let _thread_guard = HandleGuard(h_thread);

                    let wait_res = WaitForSingleObject(h_thread, 8_000);
                    if wait_res == WAIT_OBJECT_0 {
                        let _ = VirtualFreeEx(h_proc, remote_buf, 0, MEM_RELEASE);
                        let mut exit_code = 0u32;
                        if GetExitCodeThread(h_thread, &mut exit_code) != 0 && exit_code == 0 {
                            tracing::error!(
                                pid,
                                "Remote LoadLibraryW returned NULL while loading 32-bit hook DLL"
                            );
                            return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
                        }
                    } else {
                        tracing::warn!(
                            pid,
                            "LoadLibraryW remote thread timed out; leaking path buffer for safety"
                        );
                    }
                }
            }
        }

        let deadline = Instant::now() + Duration::from_secs(20);

        while Instant::now() < deadline {
            if is_event_handle_signaled(failed_event_guard.as_ref())
                || is_named_event_signaled(&failed_name)
            {
                tracing::warn!(pid, "In-process hook initialization self-check failed");
                return Err(CoreError::Conflict(
                    "game.errors.hookSelfCheckFailed".into(),
                ));
            }
            if is_event_handle_signaled(ready_event_guard.as_ref())
                || is_named_event_signaled(&ready_name)
            {
                if let Ok(HookRpcResponse::Status { snapshot }) = send_pipe_rpc(
                    pid,
                    &HookRpcRequest::GetStatus,
                    1_000,
                    PIPE_STATUS_IO_TIMEOUT_MS,
                ) {
                    if snapshot.pid == pid
                        && snapshot.protocol_version == HOOK_PROTOCOL_VERSION
                        && snapshot.insecure_verified
                    {
                        return Ok(snapshot);
                    }
                }
            } else if let Ok(HookRpcResponse::Status { snapshot }) = send_pipe_rpc(
                pid,
                &HookRpcRequest::GetStatus,
                100,
                PIPE_STATUS_IO_TIMEOUT_MS,
            ) {
                if snapshot.pid == pid
                    && snapshot.protocol_version == HOOK_PROTOCOL_VERSION
                    && snapshot.insecure_verified
                {
                    return Ok(snapshot);
                }
            }
            if matches!(query_any_hook_module(pid), ModulePresence::Absent) {
                if is_event_handle_signaled(failed_event_guard.as_ref())
                    || is_named_event_signaled(&failed_name)
                {
                    tracing::warn!(pid, "In-process hook exited after self-check failure");
                    return Err(CoreError::Conflict(
                        "game.errors.hookSelfCheckFailed".into(),
                    ));
                }
                tracing::warn!(
                    pid,
                    "In-process hook unloaded unexpectedly before signaling ready"
                );
                return Err(CoreError::Conflict("game.errors.hookAttachFailed".into()));
            }
            thread::sleep(Duration::from_millis(50));
        }

        tracing::warn!(pid, "Timed out waiting for Left 4 Dead 2 hook ready signal");
        Err(CoreError::Conflict("game.errors.hookTimeout".into()))
    }

    fn unmount_vpks(
        &self,
        pid: u32,
        paths: &[String],
        expected_map: &HotplugMapState,
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError> {
        match send_pipe_rpc(
            pid,
            &HookRpcRequest::UnmountVpks {
                paths: paths.to_vec(),
                record_session_unmount: false,
                expected_map: Some(expected_map.clone()),
            },
            2_500,
            PIPE_MUTATION_IO_TIMEOUT_MS,
        )? {
            HookRpcResponse::Unmounted {
                unmounted_vpks,
                snapshot,
            } => Ok((unmounted_vpks, snapshot)),
            HookRpcResponse::MapChanged => Err(CoreError::Conflict(
                "game.errors.mapChangedDuringHotplug".into(),
            )),
            other => Err(CoreError::InvalidInput(format!(
                "Unexpected response for UnmountVpks: {other:?}"
            ))),
        }
    }

    fn apply_hotplug(
        &self,
        pid: u32,
        unmount_vpks: &[String],
        mount_vpks: &[String],
        desired_enabled_addon_vpks: &[String],
        hints: &HotplugReloadHints,
        options: &HotplugApplyOptions,
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError> {
        match send_pipe_rpc(
            pid,
            &HookRpcRequest::ApplyHotplug {
                unmount_vpks: unmount_vpks.to_vec(),
                mount_vpks: mount_vpks.to_vec(),
                desired_enabled_addon_vpks: desired_enabled_addon_vpks.to_vec(),
                hints: hints.clone(),
                options: options.clone(),
            },
            5_000,
            PIPE_MUTATION_IO_TIMEOUT_MS,
        )? {
            HookRpcResponse::HotplugApplied { report, snapshot } => Ok((report, snapshot)),
            HookRpcResponse::MapChanged => Err(CoreError::Conflict(
                "game.errors.mapChangedDuringHotplug".into(),
            )),
            other => Err(CoreError::InvalidInput(format!(
                "Unexpected response for ApplyHotplug: {other:?}"
            ))),
        }
    }

    fn detach_hook(&self, pid: u32) -> Result<(), CoreError> {
        // Fast path: if process already exited, remove staged DLL and return cleanly without waiting.
        unsafe {
            let h_check = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid);
            if h_check.is_null() {
                if GetLastError() == ERROR_INVALID_PARAMETER {
                    let _ = fs::remove_file(self.runtime_dll_path(pid));
                    return Ok(());
                }
            } else {
                let _guard = HandleGuard(h_check);
                if WaitForSingleObject(h_check, 0) == WAIT_OBJECT_0 {
                    let _ = fs::remove_file(self.runtime_dll_path(pid));
                    return Ok(());
                }
            }
        }

        // Signal the manual-reset unhook event FIRST so any blocked RPC on the pipe thread wakes
        // immediately (<50ms) even if L4D2's main thread is synchronously loading a map.
        let mut signaled = signal_named_event(&hook_unhook_event_name(pid));
        if !signaled
            && send_pipe_rpc(
                pid,
                &HookRpcRequest::Shutdown,
                300,
                PIPE_SHUTDOWN_IO_TIMEOUT_MS,
            )
            .is_ok()
        {
            signaled = true;
        }

        if !signaled {
            if let ModulePresence::Present { base, size } = query_any_hook_module(pid) {
                unsafe {
                    let h_proc = OpenProcess(
                        PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
                        0,
                        pid,
                    );
                    if !h_proc.is_null() {
                        let _guard = HandleGuard(h_proc);
                        if verify_target_l4d2_process_handle(h_proc, None, false) {
                            if let Some(unhook_fn) = resolve_remote_module_export(
                                h_proc,
                                base,
                                size,
                                HOOK_UNHOOK_EXPORT_NAME,
                            ) {
                                let routine: unsafe extern "system" fn(*mut c_void) -> u32 =
                                    std::mem::transmute(unhook_fn);
                                let h_thread = CreateRemoteThread(
                                    h_proc,
                                    null(),
                                    0,
                                    Some(routine),
                                    null_mut(),
                                    0,
                                    null_mut(),
                                );
                                if !h_thread.is_null() {
                                    let _t_guard = HandleGuard(h_thread);
                                    let _ = WaitForSingleObject(h_thread, 2_000);
                                }
                            }
                        }
                    }
                }
            }
        }

        let failed_name = hook_failed_event_name(pid);
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if matches!(query_any_hook_module(pid), ModulePresence::Absent) {
                let _ = fs::remove_file(self.runtime_dll_path(pid));
                return Ok(());
            }
            if is_named_event_signaled(&failed_name) {
                tracing::warn!(
                    pid,
                    "Third-party module overwrote hook vtable chain; keeping DLL in safe pass-through mode"
                );
                return Err(CoreError::Conflict("game.errors.hookDetachConflict".into()));
            }
            thread::sleep(Duration::from_millis(80));
        }

        tracing::warn!(pid, "Timed out waiting for in-process hook to unload");
        Err(CoreError::Conflict("game.errors.hookDetachTimeout".into()))
    }

    fn spawn_game(
        &self,
        exe_path: &Path,
        game_root: &Path,
        args: &[String],
    ) -> Result<u32, CoreError> {
        let mut cmd = std::process::Command::new(exe_path);
        cmd.current_dir(game_root).args(args);
        let audit = CommandAudit::start("game.launch.direct", &cmd);
        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                audit.finish_spawned(Some(pid));
                Ok(pid)
            }
            Err(err) => {
                audit.finish_error(&err);
                tracing::error!(exe = %exe_path.display(), error = %err, "Failed to spawn Left 4 Dead 2 executable");
                Err(CoreError::Conflict("game.errors.launchFailed".into()))
            }
        }
    }

    fn launch_via_steam(&self, steam_exe: &Path, extra_args: &[String]) -> Result<(), CoreError> {
        let mut cmd = std::process::Command::new(steam_exe);
        cmd.arg("-applaunch").arg("550").args(extra_args);
        if let Some(parent) = steam_exe.parent() {
            cmd.current_dir(parent);
        }
        let audit = CommandAudit::start("game.launch.steam", &cmd);
        match cmd.spawn() {
            Ok(child) => {
                audit.finish_spawned(Some(child.id()));
                Ok(())
            }
            Err(err) => {
                audit.finish_error(&err);
                tracing::error!(steam_exe = %steam_exe.display(), error = %err, "Failed to launch Left 4 Dead 2 via Steam");
                Err(CoreError::Conflict("game.errors.launchFailed".into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{
        CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;

    static TEST_PIPE_NONCE: AtomicU32 = AtomicU32::new(1);

    #[test]
    fn overlapped_pipe_client_times_out_when_server_accepts_but_never_responds() {
        let pid = unsafe { GetCurrentProcessId() };
        let nonce = TEST_PIPE_NONCE.fetch_add(1, Ordering::Relaxed);
        let pipe_name = format!(r"\\.\pipe\Left4AddonsHook_ClientTimeoutTest_{pid}_{nonce}");
        let pipe_wide = to_wide_nul(&pipe_name);

        // Pre-create a listening pipe instance that accepts CreateFileW in npfs.sys
        // without ever reading or writing (simulating a stalled/paused game process).
        let server_handle = unsafe {
            CreateNamedPipeW(
                pipe_wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                2,
                65_536,
                65_536,
                0,
                null(),
            )
        };
        assert!(
            server_handle != INVALID_HANDLE_VALUE && !server_handle.is_null(),
            "CreateNamedPipeW failed"
        );
        let _server_guard = HandleGuard(server_handle);

        let started = Instant::now();
        let result = send_pipe_rpc_to_name(&pipe_name, &HookRpcRequest::GetStatus, 200, 120);
        let elapsed = started.elapsed();

        match result {
            Err(CoreError::Io(err)) => {
                assert_eq!(err.kind(), io::ErrorKind::TimedOut);
            }
            other => panic!("expected TimedOut Io error, got {other:?}"),
        }
        assert!(
            elapsed < Duration::from_millis(1_500),
            "expected prompt overlapped cancel/timeout, took {elapsed:?}"
        );
    }

    #[test]
    fn pipe_client_handles_empty_eof_and_rejects_mismatched_server_pid() {
        let pid = unsafe { GetCurrentProcessId() };
        let nonce = TEST_PIPE_NONCE.fetch_add(1, Ordering::Relaxed);
        let pipe_name = format!(r"\\.\pipe\Left4AddonsHook_EofPidTest_{pid}_{nonce}");
        let pipe_wide = to_wide_nul(&pipe_name);

        let create_server = || unsafe {
            CreateNamedPipeW(
                pipe_wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                2,
                65_536,
                65_536,
                0,
                null(),
            )
        };

        // Case 1: server accepts and disconnects immediately without writing -> UnexpectedEof.
        let srv_eof = create_server();
        assert!(srv_eof != INVALID_HANDLE_VALUE && !srv_eof.is_null());
        let srv_eof_raw = srv_eof as usize;
        let name_eof = pipe_name.clone();
        let t = thread::spawn(move || {
            let srv_eof = srv_eof_raw as HANDLE;
            let _guard = HandleGuard(srv_eof);
            let _ =
                unsafe { windows_sys::Win32::System::Pipes::ConnectNamedPipe(srv_eof, null_mut()) };
            thread::sleep(Duration::from_millis(30));
        });
        let eof_res = send_pipe_rpc_internal(&name_eof, None, &HookRpcRequest::GetStatus, 500, 500);
        t.join().unwrap();
        assert!(matches!(
            eof_res,
            Err(CoreError::Io(ref err)) if err.kind() == io::ErrorKind::UnexpectedEof
        ));

        // Case 2: server PID does not match expected_server_pid -> PermissionDenied.
        let srv_pid = create_server();
        assert!(srv_pid != INVALID_HANDLE_VALUE && !srv_pid.is_null());
        let _guard = HandleGuard(srv_pid);
        let mismatch_res = send_pipe_rpc_internal(
            &pipe_name,
            Some(pid.saturating_add(1)),
            &HookRpcRequest::GetStatus,
            500,
            500,
        );
        assert!(matches!(
            mismatch_res,
            Err(CoreError::Io(ref err)) if err.kind() == io::ErrorKind::PermissionDenied
        ));
    }
}
