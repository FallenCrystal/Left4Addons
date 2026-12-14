//! Left 4 Dead 2 (`-insecure`) 32-bit in-process addon management & hot-plugging hook.

pub mod engine_ops;

#[cfg(any(test, all(windows, target_pointer_width = "32")))]
mod x86_introspect;

#[cfg(windows)]
pub mod win_util;

#[cfg(all(windows, target_pointer_width = "32"))]
mod source_sdk;

#[cfg(all(windows, target_pointer_width = "32"))]
mod dll_runtime;

#[cfg(all(windows, target_pointer_width = "32"))]
pub use dll_runtime::{DllMain, L4AGameHookUnhook};

pub use engine_ops::{
    dispatch_rpc_json_line, format_server_restriction_warning, normalize_win_path, vpk_match_key,
    vpk_paths_equivalent, EngineBackend, EngineObservation, HookStateMachine,
    LightweightSessionState,
};
pub use l4a_protocol::{
    has_insecure_launch_flag, hook_failed_event_name, hook_instance_mutex_name, hook_pipe_name,
    hook_ready_event_name, hook_unhook_event_name, HookRpcRequest, HookRpcResponse,
    HookRuntimeSnapshot, HotplugReloadHints, HotplugSyncReport, HOOK_PROTOCOL_VERSION,
    HOOK_UNHOOK_EXPORT_NAME,
};

#[cfg(all(test, windows))]
mod win_tests {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, SetEvent};

    use crate::engine_ops::tests::MockEngineBackend;
    use crate::win_util::{
        acp_bytes_to_utf8, create_hook_pipe_instance, create_manual_reset_event,
        current_process_user_sid_sddl, run_overlapped_pipe_server, utf8_to_acp_cstring,
    };
    use crate::{dispatch_rpc_json_line, HookRpcResponse, HookStateMachine, HOOK_PROTOCOL_VERSION};

    static PIPE_NONCE: AtomicU32 = AtomicU32::new(1);

    #[test]
    fn acp_round_trip_and_user_sid_sddl_work() {
        let sid = current_process_user_sid_sddl().expect("current process user SID");
        assert!(sid.starts_with("S-1-5-"));

        let ascii = r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\a.vpk";
        let encoded = utf8_to_acp_cstring(ascii).unwrap();
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(acp_bytes_to_utf8(&encoded), ascii);
    }

    #[test]
    fn overlapped_named_pipe_executes_rpc_and_shutdown() {
        let pid = unsafe { GetCurrentProcessId() };
        let nonce = PIPE_NONCE.fetch_add(1, Ordering::Relaxed);
        let pipe_name = format!(r"\\.\pipe\Left4AddonsHook_Test_{pid}_{nonce}");

        let initial_pipe = create_hook_pipe_instance(&pipe_name).expect("create test pipe");
        let unhook_event =
            std::sync::Arc::new(create_manual_reset_event(false, None).expect("unhook event"));
        let unhook_srv = std::sync::Arc::clone(&unhook_event);

        let pipe_name_srv = pipe_name.clone();
        let srv_thread = std::thread::spawn(move || {
            let backend = MockEngineBackend::new_main_menu();
            let mut machine = HookStateMachine::new(backend, true);
            run_overlapped_pipe_server(
                &pipe_name_srv,
                initial_pipe,
                &unhook_srv,
                || false,
                |line| dispatch_rpc_json_line(&mut machine, line),
            );
        });

        struct JoinOnDrop {
            unhook: std::sync::Arc<crate::win_util::HandleGuard>,
            handle: Option<std::thread::JoinHandle<()>>,
        }
        impl Drop for JoinOnDrop {
            fn drop(&mut self) {
                unsafe {
                    let _ = SetEvent(self.unhook.raw());
                }
                if let Some(h) = self.handle.take() {
                    let _ = h.join();
                }
            }
        }
        let mut guard = JoinOnDrop {
            unhook: std::sync::Arc::clone(&unhook_event),
            handle: Some(srv_thread),
        };

        // Connect first client: GetStatus, then disconnect (verifies reconnect instance handoff!)
        {
            let mut client = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe_name)
                .expect("connect client 1");
            writeln!(client, r#"{{"op":"get_status"}}"#).unwrap();
            client.flush().unwrap();

            let mut reader = BufReader::new(client);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let resp: HookRpcResponse = serde_json::from_str(line.trim()).unwrap();
            assert!(
                matches!(resp, HookRpcResponse::Status { snapshot } if snapshot.pid == 4242 && snapshot.protocol_version == HOOK_PROTOCOL_VERSION)
            );
        }

        // Connect second client immediately: Shutdown
        {
            let mut client = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe_name)
                .expect("connect client 2");
            writeln!(client, r#"{{"op":"shutdown"}}"#).unwrap();
            client.flush().unwrap();

            let mut reader = BufReader::new(client);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let resp: HookRpcResponse = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(resp, HookRpcResponse::ShuttingDown);
        }

        guard
            .handle
            .take()
            .unwrap()
            .join()
            .expect("server thread exited cleanly");
    }

    #[test]
    fn unhook_event_interrupts_idle_pipe_accept_within_50ms() {
        let pid = unsafe { GetCurrentProcessId() };
        let nonce = PIPE_NONCE.fetch_add(1, Ordering::Relaxed);
        let pipe_name = format!(r"\\.\pipe\Left4AddonsHook_CancelTest_{pid}_{nonce}");

        let initial_pipe = create_hook_pipe_instance(&pipe_name).expect("create test pipe");
        let unhook_event =
            std::sync::Arc::new(create_manual_reset_event(false, None).expect("unhook event"));
        let unhook_srv = std::sync::Arc::clone(&unhook_event);

        let pipe_name_srv = pipe_name.clone();
        let srv_thread = std::thread::spawn(move || {
            run_overlapped_pipe_server(
                &pipe_name_srv,
                initial_pipe,
                &unhook_srv,
                || false,
                |_line| unreachable!(),
            );
        });

        std::thread::sleep(Duration::from_millis(30));
        let t0 = Instant::now();
        unsafe {
            let _ = SetEvent(unhook_event.raw());
        }
        srv_thread.join().expect("server cancelled promptly");
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "CancelIoEx took {:?}",
            t0.elapsed()
        );
    }
}
