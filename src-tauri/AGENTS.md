# src-tauri/ (desktop shell)

- Thin shell only: initialize `L4aEngine` and forward IPC. Put logic in `l4a-core`.
- New commands: add to `src/commands.rs`, register in `generate_handler!` in `src/lib.rs`, and expose in `src/api/ipc.ts`.
- CSP lives in `tauri.conf.json`; keep it tight when adding image/connect sources.
- Excluded from default `cargo test`; on Linux check with `npm run build && cargo check --target x86_64-pc-windows-gnu -p l4a-tauri`.
