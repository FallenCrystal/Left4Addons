use super::pe_exports::find_pe32_export_rva;
use super::{DiscoveredGameProcess, GameHookBridge};
use crate::error::CoreError;
use l4a_logging::process::CommandAudit;
use l4a_protocol::{
    has_insecure_launch_flag, hook_failed_event_name, hook_pipe_name, hook_ready_event_name,
    hook_unhook_event_name, HookRpcRequest, HookRpcResponse, HookRuntimeSnapshot,
    HotplugReloadHints, HotplugSyncReport, HOOK_PROTOCOL_VERSION, HOOK_UNHOOK_EXPORT_NAME,
};
use std::ffi::c_void;
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_BAD_LENGTH, ERROR_NO_MORE_FILES,
    ERROR_PARTIAL_COPY, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, HANDLE, HWND,
    INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, OPEN_EXISTING,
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
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
use windows_sys::Win32::System::Threading::{
    CreateRemoteThread, GetExitCodeThread, IsWow64Process, OpenEventW, OpenProcess,
    QueryFullProcessImageNameW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId,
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

pub struct WindowsGameHookBridge {
    exe_dir: PathBuf,
    hook_cache_dir: PathBuf,
}

impl WindowsGameHookBridge {
    pub fn new(exe_dir: PathBuf, hook_cache_dir: PathBuf) -> Self {
        let bridge = Self {
            exe_dir,
            hook_cache_dir,
        };
        bridge.prune_stale_cached_hook_dlls(None);
        bridge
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

fn query_process_exe_and_wow64(pid: u32) -> Option<(bool, Option<String>)> {
    unsafe {
        let h_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h_proc.is_null() {
            return None;
        }
        let _guard = HandleGuard(h_proc);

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

        Some((wow64 != 0, exe_path))
    }
}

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
            return InsecureProbe::MissingFlag;
        }

        let clamped_bytes = (byte_len & !1).min(32 * 1024);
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

fn is_engine_ready(pid: u32) -> bool {
    let Some(modules) = snapshot_modules_32(pid) else {
        return false;
    };
    let all_present = PREREQUISITE_MODULES.iter().all(|req| {
        modules
            .iter()
            .any(|(name, _, _)| name.eq_ignore_ascii_case(req))
    });
    all_present && has_valve001_window(pid)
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

fn send_pipe_rpc(
    pid: u32,
    request: &HookRpcRequest,
    connect_timeout_ms: u32,
) -> Result<HookRpcResponse, CoreError> {
    let pipe_name = hook_pipe_name(pid);
    let pipe_wide = to_wide_nul(&pipe_name);
    let deadline = Instant::now() + Duration::from_millis(connect_timeout_ms.max(20) as u64);

    let pipe_handle = loop {
        let handle = unsafe {
            CreateFileW(
                pipe_wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            break HandleGuard(handle);
        }
        let err = unsafe { GetLastError() };
        if Instant::now() >= deadline {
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

    let mut payload =
        serde_json::to_vec(request).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    payload.push(b'\n');

    let mut total_written = 0usize;
    while total_written < payload.len() {
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                pipe_handle.0,
                payload[total_written..].as_ptr(),
                (payload.len() - total_written) as u32,
                &mut written,
                null_mut(),
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
        }
        total_written += written as usize;
    }
    unsafe {
        let _ = FlushFileBuffers(pipe_handle.0);
    }

    let mut response_bytes = Vec::with_capacity(512);
    let mut chunk = [0u8; 1024];
    loop {
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                pipe_handle.0,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut read,
                null_mut(),
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
        }
        if read == 0 {
            break;
        }
        let slice = &chunk[..read as usize];
        if let Some(nl_pos) = slice.iter().position(|&b| b == b'\n') {
            response_bytes.extend_from_slice(&slice[..nl_pos]);
            break;
        }
        response_bytes.extend_from_slice(slice);
        if response_bytes.len() > MAX_PIPE_RESPONSE_BYTES {
            return Err(CoreError::InvalidInput("Hook 管道响应超出上限".into()));
        }
    }

    let decoded: HookRpcResponse = serde_json::from_slice(&response_bytes)
        .map_err(|e| CoreError::InvalidInput(format!("解析 Hook 响应失败: {e}")))?;

    if let HookRpcResponse::Error { code, message } = decoded {
        return Err(CoreError::Conflict(format!(
            "进程内 Hook 执行失败 ({code}): {message}"
        )));
    }

    Ok(decoded)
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

impl GameHookBridge for WindowsGameHookBridge {
    fn is_hook_dll_staged(&self) -> bool {
        self.resolve_hook_dll_source().is_some()
    }

    fn probe_process(&self) -> DiscoveredGameProcess {
        let mut fallback = DiscoveredGameProcess::NotRunning;

        for pid in enumerate_l4d2_pids() {
            let Some((is_wow64, exe_path)) = query_process_exe_and_wow64(pid) else {
                continue;
            };
            if !is_wow64 {
                continue;
            }
            match probe_wow64_insecure_flag(pid) {
                InsecureProbe::ConfirmedInsecure => {
                    let engine_ready = is_engine_ready(pid);
                    return DiscoveredGameProcess::InsecureInstance {
                        pid,
                        exe_path,
                        engine_ready,
                    };
                }
                InsecureProbe::MissingFlag => {
                    fallback = DiscoveredGameProcess::SecuredInstance { pid, exe_path };
                }
                InsecureProbe::AccessDenied => {
                    if matches!(fallback, DiscoveredGameProcess::NotRunning) {
                        fallback = DiscoveredGameProcess::ElevationRequired { pid, exe_path };
                    }
                }
                InsecureProbe::Unreadable => {}
            }
        }

        fallback
    }

    fn query_attached(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
        let Ok(HookRpcResponse::Status { snapshot }) =
            send_pipe_rpc(pid, &HookRpcRequest::GetStatus, 80)
        else {
            return None;
        };
        (snapshot.protocol_version == HOOK_PROTOCOL_VERSION && snapshot.insecure_verified)
            .then_some(snapshot)
    }

    fn ensure_attached(&self, pid: u32) -> Result<HookRuntimeSnapshot, CoreError> {
        // 第一道硬防线：注入前再次独立验证目标 PID 的 PEB32 命令行必须包含 `-insecure`
        match probe_wow64_insecure_flag(pid) {
            InsecureProbe::ConfirmedInsecure => {}
            InsecureProbe::MissingFlag => {
                return Err(CoreError::Unsupported(
                    "目标求生之路 2 实例未携带 -insecure 参数，出于 VAC 安全保护已拒绝注入 Hook"
                        .into(),
                ));
            }
            InsecureProbe::AccessDenied => {
                return Err(CoreError::Unsupported(
                    "无法读取目标求生之路 2 进程信息（权限不足），请使用相同权限级别运行".into(),
                ));
            }
            InsecureProbe::Unreadable => {
                return Err(CoreError::Conflict(
                    "目标求生之路 2 进程尚未就绪或已退出".into(),
                ));
            }
        }

        if let Ok(HookRpcResponse::Status { snapshot }) =
            send_pipe_rpc(pid, &HookRpcRequest::GetStatus, 200)
        {
            if snapshot.protocol_version == HOOK_PROTOCOL_VERSION && snapshot.insecure_verified {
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
            return Err(CoreError::Conflict(
                "求生之路 2 引擎核心模块尚未加载完毕，请等待进入主菜单".into(),
            ));
        }

        let source_dll = self.resolve_hook_dll_source().ok_or_else(|| {
            CoreError::NotFound(
                "未找到 32 位组件管理模块 hook/l4a-game-hook.dll，请重新构建完整安装包".into(),
            )
        })?;

        fs::create_dir_all(&self.hook_cache_dir)?;
        self.prune_stale_cached_hook_dlls(Some(pid));
        let runtime_dll = self.runtime_dll_path(pid);
        let runtime_dll_name = runtime_dll
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("l4a_game_hook.dll")
            .to_string();
        let failed_name = hook_failed_event_name(pid);

        match query_module_presence(pid, &runtime_dll_name) {
            ModulePresence::Unknown => {
                return Err(CoreError::Conflict(
                    "无法枚举求生之路 2 的 32 位模块快照，已放弃注入以防重复加载".into(),
                ));
            }
            ModulePresence::Present { .. } => {
                // 模块已在进程中：若此前进入安全熔断驻留态则立即快速失败，否则等待命名管道就绪，绝不二次 LoadLibrary 累加引用计数
                if is_named_event_signaled(&failed_name) {
                    return Err(CoreError::Conflict(
                        "进程内组件管理 Hook 已处于安全旁路驻留状态（可能与其他覆盖了输入虚表的插件冲突），请重启游戏后再试"
                            .into(),
                    ));
                }
            }
            ModulePresence::Absent => {
                fs::copy(&source_dll, &runtime_dll)?;

                let ModulePresence::Present {
                    base: kernel32_base,
                    size: kernel32_size,
                } = query_module_presence(pid, "kernel32.dll")
                else {
                    return Err(CoreError::Conflict(
                        "无法在目标 32 位进程中定位 kernel32.dll".into(),
                    ));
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
                        return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
                    }
                    let _proc_guard = HandleGuard(h_proc);

                    let load_library_w = resolve_remote_module_export(
                        h_proc,
                        kernel32_base,
                        kernel32_size,
                        "LoadLibraryW",
                    )
                    .ok_or_else(|| {
                        CoreError::Conflict("解析 32 位 kernel32!LoadLibraryW 导出地址失败".into())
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
                        return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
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
                        return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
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
                        return Err(CoreError::Io(io::Error::from_raw_os_error(err as i32)));
                    }
                    let _thread_guard = HandleGuard(h_thread);

                    let wait_res = WaitForSingleObject(h_thread, 8_000);
                    if wait_res == WAIT_OBJECT_0 {
                        let _ = VirtualFreeEx(h_proc, remote_buf, 0, MEM_RELEASE);
                        let mut exit_code = 0u32;
                        if GetExitCodeThread(h_thread, &mut exit_code) != 0 && exit_code == 0 {
                            return Err(CoreError::Conflict(
                                "远程 LoadLibraryW 返回 NULL，32 位 Hook DLL 加载失败".into(),
                            ));
                        }
                    } else {
                        // 遵循 L4Tweak 安全准则：等待超时时故意泄漏 520 字节远程路径缓冲，防止唤醒后 UAF
                        tracing::warn!(
                            pid,
                            "LoadLibraryW remote thread timed out; leaking path buffer for safety"
                        );
                    }
                }
            }
        }

        let ready_name = hook_ready_event_name(pid);
        let deadline = Instant::now() + Duration::from_secs(15);

        while Instant::now() < deadline {
            if is_named_event_signaled(&failed_name) {
                return Err(CoreError::Conflict(
                    "进程内组件管理 Hook 初始化自检失败（可能缺少 -insecure 或接口不兼容）".into(),
                ));
            }
            if is_named_event_signaled(&ready_name) {
                if let Ok(HookRpcResponse::Status { snapshot }) =
                    send_pipe_rpc(pid, &HookRpcRequest::GetStatus, 800)
                {
                    return Ok(snapshot);
                }
            } else if let Ok(HookRpcResponse::Status { snapshot }) =
                send_pipe_rpc(pid, &HookRpcRequest::GetStatus, 100)
            {
                return Ok(snapshot);
            }
            thread::sleep(Duration::from_millis(120));
        }

        Err(CoreError::Conflict(
            "等待求生之路 2 组件管理 Hook 就绪超时".into(),
        ))
    }

    fn unmount_vpks(
        &self,
        pid: u32,
        paths: &[String],
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError> {
        match send_pipe_rpc(
            pid,
            &HookRpcRequest::UnmountVpks {
                paths: paths.to_vec(),
            },
            2_500,
        )? {
            HookRpcResponse::Unmounted {
                unmounted_vpks,
                snapshot,
            } => Ok((unmounted_vpks, snapshot)),
            other => Err(CoreError::InvalidInput(format!(
                "UnmountVpks 返回了非预期响应: {other:?}"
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
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError> {
        match send_pipe_rpc(
            pid,
            &HookRpcRequest::ApplyHotplug {
                unmount_vpks: unmount_vpks.to_vec(),
                mount_vpks: mount_vpks.to_vec(),
                desired_enabled_addon_vpks: desired_enabled_addon_vpks.to_vec(),
                hints: hints.clone(),
            },
            5_000,
        )? {
            HookRpcResponse::HotplugApplied { report, snapshot } => Ok((report, snapshot)),
            other => Err(CoreError::InvalidInput(format!(
                "ApplyHotplug 返回了非预期响应: {other:?}"
            ))),
        }
    }

    fn detach_hook(&self, pid: u32) -> Result<(), CoreError> {
        let _ = send_pipe_rpc(pid, &HookRpcRequest::Shutdown, 600);
        let signaled = signal_named_event(&hook_unhook_event_name(pid));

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

        let failed_name = hook_failed_event_name(pid);
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if matches!(query_any_hook_module(pid), ModulePresence::Absent) {
                let _ = fs::remove_file(self.runtime_dll_path(pid));
                return Ok(());
            }
            if is_named_event_signaled(&failed_name) {
                return Err(CoreError::Conflict(
                    "检测到第三方模块覆盖了 Hook 虚表链，已切换为安全旁路驻留模式（重启游戏后彻底释放）"
                        .into(),
                ));
            }
            thread::sleep(Duration::from_millis(80));
        }

        Err(CoreError::Conflict(
            "等待进程内组件管理 Hook 安全卸载超时".into(),
        ))
    }

    fn spawn_insecure_game(
        &self,
        exe_path: &Path,
        game_root: &Path,
        args: &[String],
    ) -> Result<u32, CoreError> {
        if !args.iter().any(|a| a.eq_ignore_ascii_case("-insecure")) {
            return Err(CoreError::InvalidInput("启动参数必须包含 -insecure".into()));
        }
        let mut cmd = std::process::Command::new(exe_path);
        cmd.current_dir(game_root).args(args);
        let audit = CommandAudit::start("game.launch.insecure", &cmd);
        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                audit.finish_spawned(Some(pid));
                Ok(pid)
            }
            Err(err) => {
                audit.finish_error(&err);
                Err(CoreError::Io(err))
            }
        }
    }
}
