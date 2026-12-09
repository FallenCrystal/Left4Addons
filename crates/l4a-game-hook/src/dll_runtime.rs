//! 32-bit DLL entry points (`DllMain`, `L4AGameHookUnhook`), `-insecure` safety gate,
//! `L4Tweak`-coexistence-safe `IInputSystem::PollInputState` (`InputSystemVersion001` slot 9)
//! main-thread frame-boundary hook, overlapped pipe server, and fail-closed unload lifecycle.

use core::ffi::c_void;
use std::collections::VecDeque;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use l4a_protocol::{
    has_insecure_launch_flag, hook_failed_event_name, hook_instance_mutex_name, hook_pipe_name,
    hook_ready_event_name, hook_unhook_event_name, HookRpcRequest, HookRpcResponse,
};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, FALSE, HANDLE, HMODULE, HWND, TRUE,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::LibraryLoader::{
    DisableThreadLibraryCalls, FreeLibraryAndExitThread, GetModuleHandleExW,
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
};
use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_READWRITE};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, CreateThread, GetCurrentProcessId, ReleaseMutex, ResetEvent, SetEvent, Sleep,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_NULL};

use crate::engine_ops::{dispatch_rpc_json_line, HookStateMachine};
use crate::source_sdk::{SourceEngineBackend, INPUTSYS_SLOT_POLL_INPUT_STATE};
use crate::win_util::{
    create_first_hook_pipe_instance, create_manual_reset_event, create_manual_reset_event_status,
    run_overlapped_pipe_server, wide_null, wide_ptr_to_string, HandleGuard,
};

const ENGINE_READY_POLL_MS: u32 = 50;
const ENGINE_READY_TIMEOUT_MS: u64 = 90_000;
const STATUS_RPC_TIMEOUT_MS: u64 = 1_200;
const MUTATION_RPC_TIMEOUT_MS: u64 = 45_000;
const RECONCILE_INTERVAL_MS: u64 = 150;
const DRAIN_IN_FLIGHT_TIMEOUT_MS: u64 = 5_500;
const DRAIN_SETTLE_MS: u32 = 100;

#[cfg(not(target_arch = "x86"))]
type PollInputStateFn = unsafe extern "thiscall" fn(*mut c_void);

static DLL_MODULE: AtomicUsize = AtomicUsize::new(0);
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);
static UNLOADING: AtomicBool = AtomicBool::new(false);
static HOOK_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
static INPUT_VTABLE_SLOT_PTR: AtomicUsize = AtomicUsize::new(0);
static ORIG_POLL_INPUT_STATE: AtomicUsize = AtomicUsize::new(0);
static RPC_PENDING: AtomicBool = AtomicBool::new(false);
static LAST_RECONCILE_MS: AtomicU64 = AtomicU64::new(0);
static DIRTY_IN_GAME_HINT: AtomicBool = AtomicBool::new(false);

static UNHOOK_EVENT_SLOT: Mutex<Option<usize>> = Mutex::new(None);
static MAIN_THREAD_CTX: Mutex<Option<MainThreadContext>> = Mutex::new(None);

struct MainThreadContext {
    machine: HookStateMachine<SourceEngineBackend>,
    queue: VecDeque<Arc<RpcTask>>,
    last_reconcile_exec_ms: u64,
}

struct RpcTask {
    line: String,
    cancelled: AtomicBool,
    result: Mutex<Option<(String, bool)>>,
    done: Condvar,
}

impl RpcTask {
    fn new(line: String) -> Arc<Self> {
        Arc::new(Self {
            line,
            cancelled: AtomicBool::new(false),
            result: Mutex::new(None),
            done: Condvar::new(),
        })
    }

    fn complete(&self, payload: (String, bool)) {
        if let Ok(mut guard) = self.result.lock() {
            *guard = Some(payload);
            self.done.notify_all();
        }
    }
}

/// Lock-free RAII `DetourGuard` tracking active `hooked_poll_input_state` invocations.
struct InFlightGuard;

impl InFlightGuard {
    #[inline]
    fn enter() -> Self {
        HOOK_IN_FLIGHT.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for InFlightGuard {
    #[inline]
    fn drop(&mut self) {
        HOOK_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
    }
}

#[inline]
fn hooked_poll_fn_addr() -> usize {
    hooked_poll_input_state as *const () as usize
}

fn drain_and_reconcile_main_thread(force_lock: bool) {
    let now = unsafe { GetTickCount64() };
    let mut guard = if force_lock {
        match MAIN_THREAD_CTX.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    } else {
        match MAIN_THREAD_CTX.try_lock() {
            Ok(g) => g,
            Err(_) => return,
        }
    };

    let Some(ctx) = guard.as_mut() else {
        RPC_PENDING.store(false, Ordering::Release);
        return;
    };

    while let Some(task) = ctx.queue.pop_front() {
        if task.cancelled.load(Ordering::Acquire) {
            continue;
        }
        if UNLOADING.load(Ordering::Acquire) {
            let err_json = serde_json::to_string(&HookRpcResponse::Error {
                code: "shutting_down".to_string(),
                message: "hook is unloading".to_string(),
            })
            .unwrap_or_else(|_| {
                r#"{"status":"error","code":"shutting_down","message":"hook is unloading"}"#.into()
            });
            task.complete((err_json, false));
            continue;
        }
        let res = dispatch_rpc_json_line(&mut ctx.machine, &task.line);
        DIRTY_IN_GAME_HINT.store(ctx.machine.needs_periodic_reconcile(), Ordering::Relaxed);
        task.complete(res);
    }

    RPC_PENDING.store(false, Ordering::Release);

    if !UNLOADING.load(Ordering::Acquire)
        && now.wrapping_sub(ctx.last_reconcile_exec_ms) >= RECONCILE_INTERVAL_MS
    {
        ctx.machine.tick_reconcile();
        ctx.last_reconcile_exec_ms = now;
        LAST_RECONCILE_MS.store(now, Ordering::Relaxed);
        DIRTY_IN_GAME_HINT.store(ctx.machine.needs_periodic_reconcile(), Ordering::Relaxed);
    }
}

unsafe extern "C" fn poll_input_state_hook_body() -> usize {
    let _in_flight = InFlightGuard::enter();

    if !UNLOADING.load(Ordering::Acquire) && !SHUTDOWN_REQUESTED.load(Ordering::Acquire) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if RPC_PENDING.load(Ordering::Acquire) {
                drain_and_reconcile_main_thread(true);
            } else {
                let now = unsafe { GetTickCount64() };
                let last = LAST_RECONCILE_MS.load(Ordering::Relaxed);
                if now.wrapping_sub(last) >= RECONCILE_INTERVAL_MS
                    && LAST_RECONCILE_MS
                        .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                        .is_ok()
                {
                    drain_and_reconcile_main_thread(false);
                }
            }
        }));
    }

    ORIG_POLL_INPUT_STATE.load(Ordering::Acquire)
}

/// Frame-boundary hook on `IInputSystem::PollInputState` (`InputSystemVersion001` slot 9, `+0x24`).
/// Runs our non-blocking frame-boundary hook logic first, drops `InFlightGuard`, and tail-jumps to
/// the original `PollInputState` (`PeekMessageA`/`DispatchMessageA`) so modal drag/resize loops
/// inside `DispatchMessageA` never keep `l4a_game_hook.dll` on the call stack.
#[cfg(target_arch = "x86")]
#[unsafe(naked)]
unsafe extern "thiscall" fn hooked_poll_input_state(_this: *mut c_void) {
    core::arch::naked_asm!(
        "push ecx",
        "call {body}",
        "pop ecx",
        "test eax, eax",
        "jz 2f",
        "jmp eax",
        "2:",
        "ret",
        body = sym poll_input_state_hook_body,
    );
}

#[cfg(not(target_arch = "x86"))]
unsafe extern "thiscall" fn hooked_poll_input_state(this: *mut c_void) {
    let orig_addr = unsafe { poll_input_state_hook_body() };
    if orig_addr != 0 {
        let orig_fn: PollInputStateFn = unsafe { core::mem::transmute(orig_addr) };
        unsafe { orig_fn(this) };
    }
}

unsafe fn install_poll_input_state_hook(input_system: *mut c_void) -> bool {
    if input_system.is_null() {
        return false;
    }
    let vtable = unsafe { *(input_system as *const *mut usize) };
    if vtable.is_null() {
        return false;
    }

    let slot_ptr = unsafe { vtable.add(INPUTSYS_SLOT_POLL_INPUT_STATE) };
    let mut old_prot: u32 = 0;
    if unsafe {
        VirtualProtect(
            slot_ptr.cast::<c_void>(),
            core::mem::size_of::<usize>(),
            PAGE_READWRITE,
            &mut old_prot,
        )
    } == FALSE
    {
        return false;
    }

    let hook_addr = hooked_poll_fn_addr();
    let orig_addr = unsafe { (*(slot_ptr as *const AtomicUsize)).load(Ordering::Acquire) };
    if orig_addr == 0 || orig_addr == hook_addr {
        let mut restore_dummy: u32 = 0;
        unsafe {
            let _ = VirtualProtect(
                slot_ptr.cast::<c_void>(),
                core::mem::size_of::<usize>(),
                old_prot,
                &mut restore_dummy,
            );
        }
        return false;
    }

    // Publish ORIG_POLL_INPUT_STATE BEFORE writing the vtable slot so any concurrent reader
    // immediately sees a valid original function pointer.
    ORIG_POLL_INPUT_STATE.store(orig_addr, Ordering::SeqCst);
    INPUT_VTABLE_SLOT_PTR.store(slot_ptr as usize, Ordering::SeqCst);
    unsafe {
        (*(slot_ptr as *const AtomicUsize)).store(hook_addr, Ordering::SeqCst);
    }

    let mut restore_dummy: u32 = 0;
    unsafe {
        let _ = VirtualProtect(
            slot_ptr.cast::<c_void>(),
            core::mem::size_of::<usize>(),
            old_prot,
            &mut restore_dummy,
        );
    }
    true
}

/// Restores `vtable[9]` only if it still points to `hooked_poll_input_state`.
/// If a third-party module overwrote `vtable[9]` after us, returns `false` (fail-closed) so our
/// DLL remains mapped as a safe pass-through rather than unmapping beneath their chain!
unsafe fn uninstall_poll_input_state_hook() -> bool {
    let slot_addr = INPUT_VTABLE_SLOT_PTR.swap(0, Ordering::SeqCst);
    if slot_addr == 0 {
        return true;
    }
    let orig_addr = ORIG_POLL_INPUT_STATE.load(Ordering::SeqCst);
    if orig_addr == 0 {
        return false;
    }

    let slot_ptr = slot_addr as *mut usize;
    let mut old_prot: u32 = 0;
    if unsafe {
        VirtualProtect(
            slot_ptr.cast::<c_void>(),
            core::mem::size_of::<usize>(),
            PAGE_READWRITE,
            &mut old_prot,
        )
    } == FALSE
    {
        return false;
    }

    let hook_addr = hooked_poll_fn_addr();
    let restored = unsafe {
        (*(slot_ptr as *const AtomicUsize))
            .compare_exchange(hook_addr, orig_addr, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    };

    let mut restore_dummy: u32 = 0;
    unsafe {
        let _ = VirtualProtect(
            slot_ptr.cast::<c_void>(),
            core::mem::size_of::<usize>(),
            old_prot,
            &mut restore_dummy,
        );
    }
    restored
}

fn prune_cancelled_tasks() {
    let mut guard = match MAIN_THREAD_CTX.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(ctx) = guard.as_mut() {
        ctx.queue.retain(|t| !t.cancelled.load(Ordering::Acquire));
        if ctx.queue.is_empty() {
            RPC_PENDING.store(false, Ordering::Release);
        }
    }
}

fn execute_rpc_on_main_thread(line: &str, game_hwnd: HWND, unhook_event: HANDLE) -> (String, bool) {
    let parsed_req = serde_json::from_str::<HookRpcRequest>(line.trim()).ok();
    if matches!(parsed_req, Some(HookRpcRequest::Shutdown)) {
        let s = serde_json::to_string(&HookRpcResponse::ShuttingDown)
            .unwrap_or_else(|_| r#"{"status":"shutting_down"}"#.into());
        return (s, true);
    }
    let is_status_query = matches!(parsed_req, Some(HookRpcRequest::GetStatus));
    let timeout_ms = if is_status_query {
        STATUS_RPC_TIMEOUT_MS
    } else {
        MUTATION_RPC_TIMEOUT_MS
    };

    let task = RpcTask::new(line.to_string());
    {
        let mut guard = match MAIN_THREAD_CTX.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(ctx) = guard.as_mut() else {
            let s = serde_json::to_string(&HookRpcResponse::Error {
                code: "not_initialized".to_string(),
                message: "main thread context unavailable".to_string(),
            })
            .unwrap_or_else(|_| {
                r#"{"status":"error","code":"not_initialized","message":"unavailable"}"#.into()
            });
            return (s, false);
        };
        ctx.queue.retain(|t| !t.cancelled.load(Ordering::Acquire));
        ctx.queue.push_back(Arc::clone(&task));
        RPC_PENDING.store(true, Ordering::Release);
    }

    unsafe {
        let _ = PostMessageW(game_hwnd, WM_NULL, 0, 0);
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut guard = match task.result.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };

    loop {
        if let Some(done) = guard.take() {
            return done;
        }
        if SHUTDOWN_REQUESTED.load(Ordering::Acquire)
            || unsafe { WaitForSingleObject(unhook_event, 0) } == WAIT_OBJECT_0
        {
            task.cancelled.store(true, Ordering::Release);
            drop(guard);
            prune_cancelled_tasks();
            let s = serde_json::to_string(&HookRpcResponse::Error {
                code: "shutting_down".to_string(),
                message: "hook unhook requested during RPC".to_string(),
            })
            .unwrap_or_else(|_| {
                r#"{"status":"error","code":"shutting_down","message":"unhook requested"}"#.into()
            });
            return (s, true);
        }
        let now = Instant::now();
        if now >= deadline {
            task.cancelled.store(true, Ordering::Release);
            drop(guard);
            prune_cancelled_tasks();

            let s = serde_json::to_string(&HookRpcResponse::Error {
                code: "main_thread_timeout".to_string(),
                message: format!("timed out after {timeout_ms}ms waiting for L4D2 main thread"),
            })
            .unwrap_or_else(|_| {
                r#"{"status":"error","code":"main_thread_timeout","message":"timeout"}"#.into()
            });
            return (s, false);
        }
        let slice = (deadline - now).min(Duration::from_millis(50));
        let (next_guard, _) = match task.done.wait_timeout(guard, slice) {
            Ok(pair) => pair,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard = next_guard;
    }
}

fn clear_unhook_event_slot() {
    if let Ok(mut slot) = UNHOOK_EVENT_SLOT.lock() {
        *slot = None;
    }
}

fn clear_main_thread_ctx(blocking: bool) {
    let old = if blocking {
        match MAIN_THREAD_CTX.lock() {
            Ok(mut g) => g.take(),
            Err(mut poisoned) => poisoned.get_mut().take(),
        }
    } else {
        let start = Instant::now();
        loop {
            match MAIN_THREAD_CTX.try_lock() {
                Ok(mut g) => break g.take(),
                Err(std::sync::TryLockError::Poisoned(mut poisoned)) => {
                    break poisoned.get_mut().take();
                }
                Err(std::sync::TryLockError::WouldBlock) => {
                    if start.elapsed() >= Duration::from_millis(50) {
                        break None;
                    }
                    unsafe {
                        Sleep(2);
                    }
                }
            }
        }
    };
    RPC_PENDING.store(false, Ordering::Release);
    if let Some(mut ctx) = old {
        while let Some(task) = ctx.queue.pop_front() {
            let s = serde_json::to_string(&HookRpcResponse::Error {
                code: "shutting_down".to_string(),
                message: "hook shut down".to_string(),
            })
            .unwrap_or_else(|_| {
                r#"{"status":"error","code":"shutting_down","message":"shut down"}"#.into()
            });
            task.complete((s, true));
        }
    }
}

/// Runs the DLL lifecycle; returns `true` when safe to call `FreeLibraryAndExitThread`,
/// or `false` if fail-closed teardown requires keeping the DLL mapped inertly.
fn run_worker_lifecycle(_hmod: HMODULE) -> bool {
    let pid = unsafe { GetCurrentProcessId() };

    // 1. Single-instance per-PID mutex guard.
    let mutex_name = wide_null(&hook_instance_mutex_name(pid));
    let raw_mutex = unsafe { CreateMutexW(ptr::null(), TRUE, mutex_name.as_ptr()) };
    let mutex_err = unsafe { GetLastError() };
    let Some(instance_mutex) = HandleGuard::new(raw_mutex) else {
        return true;
    };
    if mutex_err == ERROR_ALREADY_EXISTS {
        // Another instance of l4a_game_hook is already active in this process.
        drop(instance_mutex);
        return true;
    }

    // 2. Named manual-reset lifecycle events (resetting any stale state from prior runs).
    let ready_event = create_manual_reset_event(false, Some(&hook_ready_event_name(pid)));
    let failed_event = create_manual_reset_event(false, Some(&hook_failed_event_name(pid)));
    let unhook_event_res =
        create_manual_reset_event_status(false, Some(&hook_unhook_event_name(pid)));

    let (Some(ready_event), Some(failed_event), Some((unhook_event, unhook_already_existed))) =
        (ready_event, failed_event, unhook_event_res)
    else {
        unsafe {
            let _ = ReleaseMutex(instance_mutex.raw());
        }
        return true;
    };

    unsafe {
        let _ = ResetEvent(ready_event.raw());
        let _ = ResetEvent(failed_event.raw());
        if !unhook_already_existed && !SHUTDOWN_REQUESTED.load(Ordering::Acquire) {
            let _ = ResetEvent(unhook_event.raw());
        }
    }

    if let Ok(mut slot) = UNHOOK_EVENT_SLOT.lock() {
        *slot = Some(unhook_event.raw() as usize);
        if SHUTDOWN_REQUESTED.load(Ordering::Acquire) {
            unsafe {
                let _ = SetEvent(unhook_event.raw());
            }
        }
    }

    // 3. HARD `-insecure` SAFETY GATE (must run before touching any game module, hook, or pipe!).
    let cmdline = unsafe { wide_ptr_to_string(GetCommandLineW()) };
    if !has_insecure_launch_flag(&cmdline) {
        unsafe {
            let _ = SetEvent(failed_event.raw());
        }
        clear_unhook_event_slot();
        unsafe {
            let _ = ReleaseMutex(instance_mutex.raw());
        }
        return true;
    }

    // 4. Wait up to 90s (50ms slices) for all 7 engine modules, interfaces, and PID's Valve001 window.
    let wait_start = Instant::now();
    let captured = loop {
        if SHUTDOWN_REQUESTED.load(Ordering::Acquire)
            || unsafe { WaitForSingleObject(unhook_event.raw(), 0) } == WAIT_OBJECT_0
        {
            clear_unhook_event_slot();
            unsafe {
                let _ = ReleaseMutex(instance_mutex.raw());
            }
            return true;
        }

        if let Some(cap) = SourceEngineBackend::try_capture(pid) {
            break cap;
        }

        if wait_start.elapsed() >= Duration::from_millis(ENGINE_READY_TIMEOUT_MS) {
            unsafe {
                let _ = SetEvent(failed_event.raw());
            }
            clear_unhook_event_slot();
            unsafe {
                let _ = ReleaseMutex(instance_mutex.raw());
            }
            return true;
        }

        if unsafe { WaitForSingleObject(unhook_event.raw(), ENGINE_READY_POLL_MS) } == WAIT_OBJECT_0
        {
            clear_unhook_event_slot();
            unsafe {
                let _ = ReleaseMutex(instance_mutex.raw());
            }
            return true;
        }
    };

    let game_hwnd = captured.game_hwnd;
    let input_system = captured.input_system;

    // 5. Initialize main-thread state machine, open pipe, and install `PollInputState` vtable hook.
    let now_ms = unsafe { GetTickCount64() };
    RPC_PENDING.store(false, Ordering::Release);
    LAST_RECONCILE_MS.store(now_ms, Ordering::Relaxed);
    DIRTY_IN_GAME_HINT.store(false, Ordering::Relaxed);

    {
        // Defer live engine observation to L4D2's main thread (PollInputState) so the worker
        // never dereferences whitelist or CNetChan pointers concurrently with the engine loop.
        let machine = HookStateMachine::new_deferred(captured.backend, true);
        let mut guard = match MAIN_THREAD_CTX.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = Some(MainThreadContext {
            machine,
            queue: VecDeque::new(),
            last_reconcile_exec_ms: now_ms,
        });
    }

    let pipe_name = hook_pipe_name(pid);
    let Ok(initial_pipe) = create_first_hook_pipe_instance(&pipe_name) else {
        clear_main_thread_ctx(true);
        unsafe {
            let _ = SetEvent(failed_event.raw());
        }
        clear_unhook_event_slot();
        unsafe {
            let _ = ReleaseMutex(instance_mutex.raw());
        }
        return true;
    };

    if !unsafe { install_poll_input_state_hook(input_system) } {
        drop(initial_pipe);
        clear_main_thread_ctx(true);
        unsafe {
            let _ = SetEvent(failed_event.raw());
        }
        clear_unhook_event_slot();
        unsafe {
            let _ = ReleaseMutex(instance_mutex.raw());
        }
        return true;
    }

    // Pipe and `PollInputState` frame hook are live — signal Ready!
    unsafe {
        let _ = SetEvent(ready_event.raw());
    }

    // 6. Run sequential overlapped pipe RPC server until Unhook event or Shutdown RPC.
    run_overlapped_pipe_server(
        &pipe_name,
        initial_pipe,
        &unhook_event,
        || {
            if SHUTDOWN_REQUESTED.load(Ordering::Acquire) {
                return true;
            }
            if unsafe { IsWindow(game_hwnd) } == FALSE {
                SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
                return true;
            }
            // When dirty_in_game is true, ensure the main thread wakes every ~150ms even if idle.
            if DIRTY_IN_GAME_HINT.load(Ordering::Relaxed) {
                let now = unsafe { GetTickCount64() };
                let last = LAST_RECONCILE_MS.load(Ordering::Relaxed);
                if now.wrapping_sub(last) >= RECONCILE_INTERVAL_MS {
                    unsafe {
                        let _ = PostMessageW(game_hwnd, WM_NULL, 0, 0);
                    }
                }
            }
            false
        },
        |line| {
            let (resp_json, is_shutdown) =
                execute_rpc_on_main_thread(line, game_hwnd, unhook_event.raw());
            if is_shutdown {
                SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
            }
            (resp_json, is_shutdown)
        },
    );

    // 7. Safe Teardown Sequence (`L4Tweak` fail-closed discipline).
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
    UNLOADING.store(true, Ordering::SeqCst);

    let mut unhook_ok = unsafe { uninstall_poll_input_state_hook() };

    if unsafe { IsWindow(game_hwnd) } != FALSE {
        unsafe {
            let _ = PostMessageW(game_hwnd, WM_NULL, 0, 0);
        }
    }

    let drain_start = Instant::now();
    while HOOK_IN_FLIGHT.load(Ordering::Acquire) != 0 {
        if drain_start.elapsed() >= Duration::from_millis(DRAIN_IN_FLIGHT_TIMEOUT_MS) {
            unhook_ok = false;
            break;
        }
        unsafe {
            Sleep(5);
        }
    }

    unsafe {
        Sleep(DRAIN_SETTLE_MS);
    }

    // Intentionally keep `ORIG_POLL_INPUT_STATE` populated until `FreeLibraryAndExitThread` unmaps
    // the module so any thread stalled right before `InFlightGuard::enter()` still forwards cleanly.

    unsafe {
        let _ = ResetEvent(ready_event.raw());
    }
    if !unhook_ok {
        unsafe {
            let _ = SetEvent(failed_event.raw());
        }
    }

    clear_main_thread_ctx(unhook_ok);
    clear_unhook_event_slot();

    unsafe {
        if unhook_ok {
            let _ = ReleaseMutex(instance_mutex.raw());
        }
    }
    drop(unhook_event);
    if unhook_ok {
        drop(failed_event);
        drop(ready_event);
        drop(instance_mutex);
    } else {
        // Retain both the signaled manual-reset failed_event handle and the single-instance mutex
        // while this DLL remains mapped in fail-closed pass-through mode (`L4Tweak` AbortedInert
        // discipline): host `ensure_attached` / `detach_hook` fail fast, and no differently-named
        // DLL copy can acquire the mutex or re-hook on top of our vtable chain.
        drop(ready_event);
        core::mem::forget(failed_event);
        core::mem::forget(instance_mutex);
    }

    unhook_ok
}

unsafe extern "system" fn hook_worker_thread(param: *mut c_void) -> u32 {
    let hmod = param as HMODULE;
    let can_free_library =
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_worker_lifecycle(hmod)))
        {
            Ok(ok) => ok,
            Err(_) => {
                SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
                UNLOADING.store(true, Ordering::SeqCst);
                let _ = unsafe { uninstall_poll_input_state_hook() };
                clear_main_thread_ctx(false);
                clear_unhook_event_slot();
                let pid = unsafe { GetCurrentProcessId() };
                if let Some(ready) =
                    create_manual_reset_event(false, Some(&hook_ready_event_name(pid)))
                {
                    unsafe {
                        let _ = ResetEvent(ready.raw());
                    }
                }
                if let Some(failed) =
                    create_manual_reset_event(false, Some(&hook_failed_event_name(pid)))
                {
                    unsafe {
                        let _ = SetEvent(failed.raw());
                    }
                    core::mem::forget(failed);
                }
                false
            }
        };

    if can_free_library && !hmod.is_null() {
        unsafe { FreeLibraryAndExitThread(hmod, 0) }
    }
    0
}

/// Fallback remote unhook entry exported for `CreateRemoteThread` teardown when named events
/// are unavailable.
///
/// # Safety
/// Invoked by the Windows thread starter (`LPTHREAD_START_ROUTINE` ABI) inside the target 32-bit
/// `left4dead2.exe` process; `_param` is unused.
#[no_mangle]
pub unsafe extern "system" fn L4AGameHookUnhook(_param: *mut c_void) -> u32 {
    // Pin an extra OS loader reference on this DLL BEFORE signaling `SHUTDOWN_REQUESTED` so
    // `hook_worker_thread`'s `FreeLibraryAndExitThread` cannot unmap our `.text` pages while
    // this remote thread is still dropping `UNHOOK_EVENT_SLOT` or executing its epilogue.
    let mut pinned_hmod: HMODULE = ptr::null_mut();
    let pinned = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            L4AGameHookUnhook as *const () as *const u16,
            &mut pinned_hmod,
        )
    } != FALSE
        && !pinned_hmod.is_null();

    {
        SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
        if let Ok(guard) = UNHOOK_EVENT_SLOT.lock() {
            if let Some(raw_handle) = *guard {
                unsafe {
                    let _ = SetEvent(raw_handle as HANDLE);
                }
            }
        }
    }

    if pinned {
        unsafe { FreeLibraryAndExitThread(pinned_hmod, 0) }
    }
    0
}

/// Win32 DLL entry point for the 32-bit in-process Left 4 Dead 2 (`-insecure`) addon hook.
///
/// # Safety
/// Called by the Windows PE loader under the loader lock; `hinst_dll` must be a valid module
/// handle when `fdw_reason == DLL_PROCESS_ATTACH`.
#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst_dll: HMODULE,
    fdw_reason: u32,
    _lpv_reserved: *mut c_void,
) -> BOOL {
    if fdw_reason == DLL_PROCESS_ATTACH {
        unsafe {
            let _ = DisableThreadLibraryCalls(hinst_dll);
        }
        DLL_MODULE.store(hinst_dll as usize, Ordering::SeqCst);
        SHUTDOWN_REQUESTED.store(false, Ordering::SeqCst);
        UNLOADING.store(false, Ordering::SeqCst);

        let thread_handle = unsafe {
            CreateThread(
                ptr::null(),
                0,
                Some(hook_worker_thread),
                hinst_dll,
                0,
                ptr::null_mut(),
            )
        };
        if thread_handle.is_null() {
            return FALSE;
        }
        unsafe {
            let _ = CloseHandle(thread_handle);
        }
    }
    TRUE
}
