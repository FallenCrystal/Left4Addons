# src-catalog/ (catalog admin console)

- React console for `l4a-server`, served at `/admin/`. API client lives in `api.ts`.
- `npm run catalog:build` writes to `crates/l4a-server/web-dist`, which is embedded at server build time; rebuild before testing the server UI.
- `npm run catalog:dev` proxies `/api` to `http://127.0.0.1:8787`.
- Keep in sync with [catalog-server-api.md](../docs/api/catalog-server-api.md).
