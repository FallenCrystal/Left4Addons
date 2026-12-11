# l4a-server

- Standalone Axum/SQLite catalog service with SteamKit CM upstream and MCP endpoint.
- Admin UI is embedded from `web-dist/` (built by `npm run catalog:build`).
- Route changes must update [catalog-server-api.md](../../docs/api/catalog-server-api.md).
- Run `cargo test -p l4a-server`; local run: `cargo run -p l4a-server -- --config ./catalog.toml`.
