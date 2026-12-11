# l4a-core

- Owns application logic: engine, SQLite (`db/`), mirror routing, Steam, Workshop providers, filter, grouping, reconcile.
- Schema changes go through `db/migrations.rs` as new versioned migrations; never rewrite applied ones.
- External effects stay behind traits (`SteamBridge`, providers, `MirrorRouter`); tests use `MockSteamBridge`, temp dirs and local HTTP fixtures (`tests/support`).
- Run `cargo test -p l4a-core`.
