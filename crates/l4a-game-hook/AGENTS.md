# l4a-game-hook

- In-process hotplug hook for 32-bit L4D2 started with `-insecure`; DLL code is gated on `all(windows, target_pointer_width = "32")`.
- Keep platform-independent logic in `engine_ops.rs` so it stays testable on any host.
- RPC types live in `l4a-protocol`; bump `HOOK_PROTOCOL_VERSION` on changes.
- Not a default member: `cargo test -p l4a-game-hook`; CI also runs clippy for `i686-pc-windows-msvc`. Design: [09-insecure-game-hook-hotplug.md](../../docs/architecture/09-insecure-game-hook-hotplug.md).
