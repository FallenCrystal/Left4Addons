# src/ (desktop UI)

- All Tauri `invoke`/`listen` calls go through `api/ipc.ts`; its types mirror `l4a-protocol` (snake_case serde).
- New IPC commands also need a browser-preview implementation in `api/previewStore.ts` so `npm run dev` keeps working.
- Add every UI string to both `i18n/en.ts` and `i18n/zh.ts`.
- Tests sit next to the module (`*.test.ts(x)`); run `npm run lint && npm run typecheck && npm test`.
