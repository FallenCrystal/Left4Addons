//! Windows UTF-16 / `CP_ACP` encoding helpers, SDDL-restricted overlapped named pipe server I/O,
//! and RAII Win32 handle management.
//!
//! Compiled on both 32-bit and 64-bit Windows so the overlapped pipe protocol and `CP_ACP`
//! conversions can be directly integration-tested on 64-bit hosts via `cargo test -p l4a-game-hook`.

use std::ptr;

use l4a_protocol::HookRpcResponse;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS,
    ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_MORE_DATA,
    ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, FALSE,
    HANDLE, HLOCAL, INVALID_HANDLE_VALUE, TRUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Globalization::{
    GetACP, MultiByteToWideChar, WideCharToMultiByte, CP_ACP, CP_UTF8,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenAppContainerSid, TokenUser, PSECURITY_DESCRIPTOR,
    SECURITY_ATTRIBUTES, TOKEN_APPCONTAINER_INFORMATION, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, GetFileAttributesW, GetLongPathNameW, GetShortPathNameW, ReadFile, WriteFile,
    FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
    INVALID_FILE_ATTRIBUTES, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, ResetEvent, WaitForMultipleObjects,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

pub const MAX_RPC_LINE_BYTES: usize = 4 * 1024 * 1024;
const PIPE_IO_BUFFER_SIZE: u32 = 65_536;
const PIPE_MAX_INSTANCES: u32 = 4;
const PIPE_WAIT_SLICE_MS: u32 = 250;

/// RAII wrapper for Win32 `HANDLE`s (`NULL` and `INVALID_HANDLE_VALUE` are treated as empty).
pub struct HandleGuard(pub HANDLE);

// SAFETY: Win32 kernel `HANDLE`s (events, pipes, tokens) are process-wide kernel object handles
// and can be safely transferred across threads in the same process.
unsafe impl Send for HandleGuard {}
unsafe impl Sync for HandleGuard {}

impl HandleGuard {
    #[inline]
    pub fn new(handle: HANDLE) -> Option<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(handle))
        }
    }

    #[inline]
    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = ptr::null_mut();
        }
    }
}

/// Encodes a Rust UTF-8 string as a null-terminated UTF-16 buffer for Win32 `*W` APIs.
pub fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads a null-terminated UTF-16 pointer (such as `GetCommandLineW()`) into a Rust `String`.
///
/// # Safety
/// `ptr` must be either null or point to a valid null-terminated UTF-16 buffer.
pub unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf16_lossy(slice)
}

/// Checks whether a regular file exists at `path` via `GetFileAttributesW`.
pub fn path_exists_win32(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let wide = wide_null(path);
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0
}

fn try_short_path_wide(wide_with_nul: &[u16]) -> Option<Vec<u16>> {
    let needed = unsafe { GetShortPathNameW(wide_with_nul.as_ptr(), ptr::null_mut(), 0) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; (needed as usize) + 1];
    let written =
        unsafe { GetShortPathNameW(wide_with_nul.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if written == 0 || (written as usize) >= buf.len() {
        return None;
    }
    buf.truncate((written as usize) + 1);
    buf[written as usize] = 0;
    Some(buf)
}

fn encode_wide_to_acp(wide_with_nul: &[u16]) -> Option<(Vec<u8>, bool)> {
    let mut used_default: BOOL = FALSE;
    // Windows UTF-8 Beta (`GetACP() == CP_UTF8`) rejects non-NULL `lpUsedDefaultChar` with
    // `ERROR_INVALID_PARAMETER`; UTF-8 represents all valid Unicode scalars losslessly.
    let is_utf8_acp = unsafe { GetACP() } == CP_UTF8;
    let used_default_ptr = if is_utf8_acp {
        ptr::null_mut()
    } else {
        &mut used_default
    };
    let needed = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            wide_with_nul.as_ptr(),
            wide_with_nul.len() as i32,
            ptr::null_mut(),
            0,
            ptr::null(),
            used_default_ptr,
        )
    };
    if needed <= 0 {
        return None;
    }
    let mut out = vec![0u8; needed as usize];
    used_default = FALSE;
    let used_default_ptr = if is_utf8_acp {
        ptr::null_mut()
    } else {
        &mut used_default
    };
    let written = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            wide_with_nul.as_ptr(),
            wide_with_nul.len() as i32,
            out.as_mut_ptr(),
            out.len() as i32,
            ptr::null(),
            used_default_ptr,
        )
    };
    if written <= 0 {
        return None;
    }
    if out.last() != Some(&0) {
        out.push(0);
    }
    Some((out, used_default != FALSE))
}

/// Resolves an 8.3 short path (containing `'~'`) back to its full UTF-8 long path when present on disk.
pub fn try_long_path_utf8(path: &str) -> Option<String> {
    if path.is_empty() || !path.contains('~') {
        return None;
    }
    let wide = wide_null(path);
    let needed = unsafe { GetLongPathNameW(wide.as_ptr(), ptr::null_mut(), 0) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; (needed as usize) + 1];
    let written = unsafe { GetLongPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if written == 0 || (written as usize) >= buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..written as usize]))
}

/// Lowercases the directory prefix (up to and including the last `\` or `/`) of an ASCII/8.3
/// null-terminated path buffer so `GetShortPathNameW` output preserves `ShouldLoadAddons` casing.
fn lowercase_ascii_dir_prefix_in_place(c_bytes: &mut [u8]) {
    let end = c_bytes
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(c_bytes.len());
    if let Some(sep_idx) = c_bytes[..end]
        .iter()
        .rposition(|&b| b == b'\\' || b == b'/')
    {
        for b in &mut c_bytes[..=sep_idx] {
            if *b == b'/' {
                *b = b'\\';
            } else {
                b.make_ascii_lowercase();
            }
        }
    }
}

/// Encodes a VPK file path into a null-terminated `CP_ACP` byte string, returning `(acp_bytes, used_8dot3_short_path)`.
///
/// Returns `None` if `path` contains Unicode characters unmappable in `CP_ACP` and no 8.3 short
/// path is available (e.g. on NTFS data volumes with 8.3 disabled), rather than returning corrupted `'?'` bytes.
pub fn utf8_vpk_path_to_acp_cstring(s: &str) -> Option<(Vec<u8>, bool)> {
    if s.bytes().any(|b| b == 0) {
        return None;
    }
    if s.is_ascii() && s.len() < 260 {
        let mut out = Vec::with_capacity(s.len() + 1);
        out.extend_from_slice(s.as_bytes());
        out.push(0);
        return Some((out, false));
    }

    let wide = wide_null(s);
    let (acp, had_unmapped) = encode_wide_to_acp(&wide)?;
    if !had_unmapped && acp.len() <= 260 {
        return Some((acp, false));
    }

    if let Some(short_wide) = try_short_path_wide(&wide) {
        if let Some((mut short_acp, short_unmapped)) = encode_wide_to_acp(&short_wide) {
            if !short_unmapped && (!had_unmapped || short_acp.len() <= 260) {
                lowercase_ascii_dir_prefix_in_place(&mut short_acp);
                return Some((short_acp, true));
            }
        }
    }

    if !had_unmapped {
        return Some((acp, false));
    }
    None
}

/// Converts a UTF-8 path/command into a null-terminated `CP_ACP` byte buffer suitable for
/// Source Engine's `filesystem_stdio.dll` (`FindFirstFileA` / `CreateFileA`).
///
/// If `path` contains Unicode characters outside the active Windows code page (`CP_ACP`) and
/// exists on disk, falls back to `GetShortPathNameW` (8.3 ASCII short path) when available,
/// or returns `None` if unmappable without an 8.3 short name.
pub fn utf8_to_acp_cstring(s: &str) -> Option<Vec<u8>> {
    utf8_vpk_path_to_acp_cstring(s).map(|(bytes, _)| bytes)
}

/// Converts a `CP_ACP` byte slice (without trailing NUL) returned by `VFileSystem018` into UTF-8.
pub fn acp_bytes_to_utf8(bytes: &[u8]) -> String {
    let nul_pos = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = &bytes[..nul_pos];
    if slice.is_empty() {
        return String::new();
    }
    if slice.is_ascii() {
        return String::from_utf8_lossy(slice).into_owned();
    }
    let wide_len = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            slice.as_ptr(),
            slice.len() as i32,
            ptr::null_mut(),
            0,
        )
    };
    if wide_len <= 0 {
        return String::from_utf8_lossy(slice).into_owned();
    }
    let mut wide = vec![0u16; wide_len as usize];
    let written = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            slice.as_ptr(),
            slice.len() as i32,
            wide.as_mut_ptr(),
            wide.len() as i32,
        )
    };
    if written <= 0 {
        return String::from_utf8_lossy(slice).into_owned();
    }
    wide.truncate(written as usize);
    String::from_utf16_lossy(&wide)
}

/// Reads a null-terminated `CP_ACP` C string pointer into UTF-8.
///
/// # Safety
/// `ptr` must be either null or point to a valid null-terminated byte string.
pub unsafe fn acp_ptr_to_utf8(ptr: *const u8) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    acp_bytes_to_utf8(slice)
}

unsafe fn sid_to_string_sddl(sid: *mut core::ffi::c_void) -> Option<String> {
    if sid.is_null() {
        return None;
    }
    let mut sid_wstr: *mut u16 = ptr::null_mut();
    let converted = unsafe { ConvertSidToStringSidW(sid, &mut sid_wstr) };
    if converted == FALSE || sid_wstr.is_null() {
        return None;
    }
    let sid_str = unsafe { wide_ptr_to_string(sid_wstr) };
    unsafe {
        let _ = LocalFree(sid_wstr as HLOCAL);
    }
    if sid_str.is_empty() {
        None
    } else {
        Some(sid_str)
    }
}

/// Queries the current process token's user SID string (e.g., `"S-1-5-21-..."`) for SDDL ACL construction.
pub fn current_process_user_sid_sddl() -> Option<String> {
    let mut raw_token: HANDLE = ptr::null_mut();
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) };
    if opened == FALSE {
        return None;
    }
    let token = HandleGuard::new(raw_token)?;

    let mut needed = 0u32;
    unsafe {
        let _ = GetTokenInformation(token.raw(), TokenUser, ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return None;
    }

    let mut buf = vec![0u8; needed as usize];
    let ok = unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    };
    if ok == FALSE {
        return None;
    }

    let token_user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    unsafe { sid_to_string_sddl(token_user.User.Sid) }
}

/// If running inside a Windows AppContainer (such as a sandboxed test runner), returns the
/// `S-1-15-2-...` package SID so same-container pipe clients pass kernel AppContainer access checks.
/// Returns `None` for normal Win32 desktop processes (`left4dead2.exe` / `Left4Addons.exe`).
pub fn current_process_appcontainer_sid_sddl() -> Option<String> {
    let mut raw_token: HANDLE = ptr::null_mut();
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) };
    if opened == FALSE {
        return None;
    }
    let token = HandleGuard::new(raw_token)?;

    let mut needed = 0u32;
    unsafe {
        let _ = GetTokenInformation(
            token.raw(),
            TokenAppContainerSid,
            ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return None;
    }

    let mut buf = vec![0u8; needed as usize];
    let ok = unsafe {
        GetTokenInformation(
            token.raw(),
            TokenAppContainerSid,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    };
    if ok == FALSE {
        return None;
    }

    let info = unsafe { &*(buf.as_ptr() as *const TOKEN_APPCONTAINER_INFORMATION) };
    unsafe { sid_to_string_sddl(info.TokenAppContainer) }
}

/// Creates a manual-reset Win32 event and reports whether it already existed.
pub fn create_manual_reset_event_status(
    initial_state: bool,
    name: Option<&str>,
) -> Option<(HandleGuard, bool)> {
    let wide = name.map(wide_null);
    let name_ptr = wide.as_ref().map_or(ptr::null(), |w| w.as_ptr());
    let h = unsafe {
        CreateEventW(
            ptr::null(),
            TRUE,
            if initial_state { TRUE } else { FALSE },
            name_ptr,
        )
    };
    let already_existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    HandleGuard::new(h).map(|guard| (guard, already_existed))
}

/// Creates a manual-reset Win32 event (named or anonymous).
pub fn create_manual_reset_event(initial_state: bool, name: Option<&str>) -> Option<HandleGuard> {
    create_manual_reset_event_status(initial_state, name).map(|(guard, _)| guard)
}

fn create_hook_pipe_instance_with_mode(
    pipe_name: &str,
    first_instance: bool,
) -> Result<HandleGuard, u32> {
    let pipe_w = wide_null(pipe_name);
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first_instance {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;

    let mut candidate_sddls = Vec::with_capacity(2);
    if let Some(sid) = current_process_user_sid_sddl() {
        let mut sddl = format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{sid})");
        if let Some(ac_sid) = current_process_appcontainer_sid_sddl() {
            sddl.push_str(&format!("(A;;GA;;;{ac_sid})"));
        }
        candidate_sddls.push(sddl);
    }
    candidate_sddls.push("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)".to_string());

    let mut last_err = ERROR_ACCESS_DENIED;
    for sddl in &candidate_sddls {
        let sddl_w = wide_null(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == FALSE || sd.is_null() {
            last_err = unsafe { GetLastError() };
            continue;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: core::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: FALSE,
        };
        let handle = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                open_mode,
                pipe_mode,
                PIPE_MAX_INSTANCES,
                PIPE_IO_BUFFER_SIZE,
                PIPE_IO_BUFFER_SIZE,
                0,
                &sa,
            )
        };
        let err = unsafe { GetLastError() };
        unsafe {
            let _ = LocalFree(sd as HLOCAL);
        }
        if let Some(guard) = HandleGuard::new(handle) {
            return Ok(guard);
        }
        // Fail fast if another process squatted the pipe name (`ERROR_ACCESS_DENIED`): never
        // downgrade to a weaker DACL after a pipe creation denial.
        if err == ERROR_ACCESS_DENIED {
            return Err(err);
        }
        last_err = err;
    }

    // Fail closed if SDDL conversion never produced a valid security descriptor on an untrusted
    // pipe name; only use default token DACL when `current_process_user_sid_sddl` + OW failed
    // due to SDDL API unavailability rather than pipe access denial.
    if last_err == ERROR_ACCESS_DENIED {
        return Err(last_err);
    }
    let handle = unsafe {
        CreateNamedPipeW(
            pipe_w.as_ptr(),
            open_mode,
            pipe_mode,
            PIPE_MAX_INSTANCES,
            PIPE_IO_BUFFER_SIZE,
            PIPE_IO_BUFFER_SIZE,
            0,
            ptr::null(),
        )
    };
    HandleGuard::new(handle).ok_or_else(|| unsafe { GetLastError() })
}

/// Creates a single overlapped named-pipe server instance restricted to LocalSystem, Administrators,
/// and the current user SID (failing fast on access denial instead of weakening the DACL).
pub fn create_hook_pipe_instance(pipe_name: &str) -> Result<HandleGuard, u32> {
    create_hook_pipe_instance_with_mode(pipe_name, false)
}

/// Creates the initial overlapped named-pipe server instance enforcing `FILE_FLAG_FIRST_PIPE_INSTANCE`
/// so no external process can pre-squat the pipe name.
pub fn create_first_hook_pipe_instance(pipe_name: &str) -> Result<HandleGuard, u32> {
    create_hook_pipe_instance_with_mode(pipe_name, true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitIoOutcome {
    Completed(u32),
    PeerClosed,
    Interrupted,
    IoError(u32),
}

unsafe fn cancel_and_drain_overlapped(pipe: HANDLE, ov: &mut OVERLAPPED) {
    unsafe {
        let _ = CancelIoEx(pipe, ov);
        let mut dummy = 0u32;
        let _ = GetOverlappedResult(pipe, ov, &mut dummy, TRUE);
    }
}

unsafe fn wait_overlapped_interruptible<F>(
    pipe: HANDLE,
    ov: &mut OVERLAPPED,
    io_event: HANDLE,
    unhook_event: HANDLE,
    should_abort: &mut F,
) -> WaitIoOutcome
where
    F: FnMut() -> bool,
{
    let handles = [io_event, unhook_event];
    loop {
        if should_abort() {
            unsafe { cancel_and_drain_overlapped(pipe, ov) };
            return WaitIoOutcome::Interrupted;
        }

        let wait_rc =
            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), FALSE, PIPE_WAIT_SLICE_MS) };
        if wait_rc == WAIT_OBJECT_0 {
            let mut transferred = 0u32;
            let ok = unsafe { GetOverlappedResult(pipe, ov, &mut transferred, FALSE) };
            if ok != FALSE {
                return WaitIoOutcome::Completed(transferred);
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_INCOMPLETE {
                unsafe {
                    let _ = ResetEvent(io_event);
                }
                let mut recheck = 0u32;
                if unsafe { GetOverlappedResult(pipe, ov, &mut recheck, FALSE) } != FALSE {
                    return WaitIoOutcome::Completed(recheck);
                }
                let recheck_err = unsafe { GetLastError() };
                return match recheck_err {
                    ERROR_MORE_DATA => WaitIoOutcome::Completed(recheck),
                    ERROR_IO_INCOMPLETE => continue,
                    ERROR_BROKEN_PIPE | ERROR_HANDLE_EOF | ERROR_NO_DATA | ERROR_PIPE_LISTENING => {
                        WaitIoOutcome::PeerClosed
                    }
                    ERROR_OPERATION_ABORTED => WaitIoOutcome::Interrupted,
                    other => WaitIoOutcome::IoError(other),
                };
            }
            return match err {
                ERROR_MORE_DATA => WaitIoOutcome::Completed(transferred),
                ERROR_BROKEN_PIPE | ERROR_HANDLE_EOF | ERROR_NO_DATA | ERROR_PIPE_LISTENING => {
                    WaitIoOutcome::PeerClosed
                }
                ERROR_OPERATION_ABORTED => WaitIoOutcome::Interrupted,
                other => WaitIoOutcome::IoError(other),
            };
        } else if wait_rc == WAIT_OBJECT_0 + 1 {
            unsafe { cancel_and_drain_overlapped(pipe, ov) };
            return WaitIoOutcome::Interrupted;
        } else if wait_rc == WAIT_TIMEOUT {
            continue;
        } else {
            let err = unsafe { GetLastError() };
            unsafe { cancel_and_drain_overlapped(pipe, ov) };
            return WaitIoOutcome::IoError(err);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectOutcome {
    Connected,
    ClientDisconnectedEarly,
    Interrupted,
}

fn connect_pipe_interruptible<F>(
    pipe: HANDLE,
    io_event: HANDLE,
    unhook_event: HANDLE,
    should_abort: &mut F,
) -> Result<ConnectOutcome, u32>
where
    F: FnMut() -> bool,
{
    if should_abort() {
        return Ok(ConnectOutcome::Interrupted);
    }

    unsafe {
        let _ = ResetEvent(io_event);
    }
    let mut ov: OVERLAPPED = unsafe { core::mem::zeroed() };
    ov.hEvent = io_event;

    let ok = unsafe { ConnectNamedPipe(pipe, &mut ov) };
    if ok != FALSE {
        return Ok(ConnectOutcome::Connected);
    }

    let err = unsafe { GetLastError() };
    match err {
        ERROR_PIPE_CONNECTED => Ok(ConnectOutcome::Connected),
        ERROR_IO_PENDING => {
            match unsafe {
                wait_overlapped_interruptible(pipe, &mut ov, io_event, unhook_event, should_abort)
            } {
                WaitIoOutcome::Completed(_) => Ok(ConnectOutcome::Connected),
                WaitIoOutcome::Interrupted => Ok(ConnectOutcome::Interrupted),
                WaitIoOutcome::PeerClosed => Ok(ConnectOutcome::ClientDisconnectedEarly),
                WaitIoOutcome::IoError(e) => Err(e),
            }
        }
        ERROR_NO_DATA | ERROR_BROKEN_PIPE => Ok(ConnectOutcome::ClientDisconnectedEarly),
        other => Err(other),
    }
}

fn write_pipe_all_interruptible<F>(
    pipe: HANDLE,
    io_event: HANDLE,
    unhook_event: HANDLE,
    mut data: &[u8],
    should_abort: &mut F,
) -> bool
where
    F: FnMut() -> bool,
{
    while !data.is_empty() {
        if should_abort() {
            return false;
        }
        unsafe {
            let _ = ResetEvent(io_event);
        }
        let mut ov: OVERLAPPED = unsafe { core::mem::zeroed() };
        ov.hEvent = io_event;

        let mut written = 0u32;
        let chunk_len = data.len().min(PIPE_IO_BUFFER_SIZE as usize) as u32;
        let ok = unsafe { WriteFile(pipe, data.as_ptr(), chunk_len, &mut written, &mut ov) };

        let actual = if ok != FALSE {
            written
        } else {
            let err = unsafe { GetLastError() };
            if err != ERROR_IO_PENDING {
                return false;
            }
            match unsafe {
                wait_overlapped_interruptible(pipe, &mut ov, io_event, unhook_event, should_abort)
            } {
                WaitIoOutcome::Completed(n) => n,
                _ => return false,
            }
        };

        if actual == 0 {
            return false;
        }
        data = &data[actual as usize..];
    }
    true
}

/// Runs the sequential overlapped named-pipe JSON RPC accept loop until `unhook_event` is
/// signaled, `on_idle_poll` returns `true` (abort), or `handle_line` returns `(_, true)` (`Shutdown`).
pub fn run_overlapped_pipe_server<P, H>(
    pipe_name: &str,
    initial_pipe: HandleGuard,
    unhook_event: &HandleGuard,
    mut on_idle_poll: P,
    mut handle_line: H,
) where
    P: FnMut() -> bool,
    H: FnMut(&str) -> (String, bool),
{
    let Some(io_event) = create_manual_reset_event(false, None) else {
        return;
    };
    let unhook_raw = unhook_event.raw();

    let mut current_pipe = Some(initial_pipe);
    // Keep one pre-created standby instance open so back-to-back clients never hit ENOENT or PIPE_BUSY.
    let mut standby_pipe = create_hook_pipe_instance(pipe_name).ok();

    loop {
        if on_idle_poll()
            || unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(unhook_raw, 0) }
                == WAIT_OBJECT_0
        {
            break;
        }

        let pipe_guard = match current_pipe.take().or_else(|| standby_pipe.take()) {
            Some(g) => g,
            None => match create_hook_pipe_instance(pipe_name) {
                Ok(g) => g,
                Err(_) => break,
            },
        };
        if standby_pipe.is_none() {
            standby_pipe = create_hook_pipe_instance(pipe_name).ok();
        }

        match connect_pipe_interruptible(
            pipe_guard.raw(),
            io_event.raw(),
            unhook_raw,
            &mut on_idle_poll,
        ) {
            Ok(ConnectOutcome::Connected) => {}
            Ok(ConnectOutcome::Interrupted) => {
                drop(pipe_guard);
                break;
            }
            Ok(ConnectOutcome::ClientDisconnectedEarly) => {
                unsafe {
                    let _ = DisconnectNamedPipe(pipe_guard.raw());
                }
                drop(pipe_guard);
                current_pipe = standby_pipe.take();
                continue;
            }
            Err(_) => {
                drop(pipe_guard);
                break;
            }
        }

        let mut shutdown_after_client = false;
        let mut recv_buf: Vec<u8> = Vec::with_capacity(4096);
        let mut chunk = [0u8; 4096];

        'client: loop {
            while let Some(nl_pos) = recv_buf.iter().position(|&b| b == b'\n') {
                let mut line_bytes: Vec<u8> = recv_buf.drain(..=nl_pos).collect();
                while matches!(line_bytes.last(), Some(b'\n' | b'\r')) {
                    line_bytes.pop();
                }
                if line_bytes.iter().all(|b| b.is_ascii_whitespace()) {
                    continue;
                }

                let (mut resp_json, is_shutdown) = match std::str::from_utf8(&line_bytes) {
                    Ok(line_str) => handle_line(line_str),
                    Err(err) => {
                        let resp = HookRpcResponse::Error {
                            code: "invalid_utf8".to_string(),
                            message: format!("request is not valid UTF-8: {err}"),
                        };
                        let s = serde_json::to_string(&resp).unwrap_or_else(|_| {
                            r#"{"status":"error","code":"invalid_utf8","message":"invalid UTF-8"}"#
                                .into()
                        });
                        (s, false)
                    }
                };
                resp_json.push('\n');

                // For Shutdown, still deliver the ShuttingDown response frame even if abort flag flips.
                let mut write_abort = || !is_shutdown && on_idle_poll();
                if !write_pipe_all_interruptible(
                    pipe_guard.raw(),
                    io_event.raw(),
                    unhook_raw,
                    resp_json.as_bytes(),
                    &mut write_abort,
                ) {
                    break 'client;
                }

                if is_shutdown {
                    unsafe {
                        let _ = FlushFileBuffers(pipe_guard.raw());
                    }
                    shutdown_after_client = true;
                    break 'client;
                }
            }

            if recv_buf.len() > MAX_RPC_LINE_BYTES {
                let resp = HookRpcResponse::Error {
                    code: "frame_too_large".to_string(),
                    message: format!(
                        "RPC request exceeded {MAX_RPC_LINE_BYTES} bytes without newline"
                    ),
                };
                if let Ok(mut s) = serde_json::to_string(&resp) {
                    s.push('\n');
                    let _ = write_pipe_all_interruptible(
                        pipe_guard.raw(),
                        io_event.raw(),
                        unhook_raw,
                        s.as_bytes(),
                        &mut on_idle_poll,
                    );
                }
                break 'client;
            }

            if on_idle_poll() {
                break 'client;
            }

            unsafe {
                let _ = ResetEvent(io_event.raw());
            }
            let mut ov: OVERLAPPED = unsafe { core::mem::zeroed() };
            ov.hEvent = io_event.raw();
            let mut read_bytes = 0u32;

            let ok = unsafe {
                ReadFile(
                    pipe_guard.raw(),
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut read_bytes,
                    &mut ov,
                )
            };

            let n = if ok != FALSE {
                read_bytes
            } else {
                let err = unsafe { GetLastError() };
                match err {
                    ERROR_IO_PENDING => {
                        match unsafe {
                            wait_overlapped_interruptible(
                                pipe_guard.raw(),
                                &mut ov,
                                io_event.raw(),
                                unhook_raw,
                                &mut on_idle_poll,
                            )
                        } {
                            WaitIoOutcome::Completed(bytes) => bytes,
                            _ => break 'client,
                        }
                    }
                    ERROR_MORE_DATA => read_bytes,
                    _ => break 'client,
                }
            };

            if n == 0 {
                break 'client;
            }
            recv_buf.extend_from_slice(&chunk[..n as usize]);
        }

        if shutdown_after_client
            || on_idle_poll()
            || unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(unhook_raw, 0) }
                == WAIT_OBJECT_0
        {
            unsafe {
                let _ = DisconnectNamedPipe(pipe_guard.raw());
            }
            drop(pipe_guard);
            drop(standby_pipe);
            break;
        }

        // Close finished instance and promote the pre-opened standby instance for the next client.
        unsafe {
            let _ = DisconnectNamedPipe(pipe_guard.raw());
        }
        drop(pipe_guard);
        current_pipe = standby_pipe.take();
    }
}
