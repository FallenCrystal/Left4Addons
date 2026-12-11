# l4a-protocol

- Shared DTOs and events only: no I/O, no business logic.
- Wire format is serde `snake_case`; changes affect `src/api/ipc.ts`, `l4a-server` and `src-catalog`, so update them together.
- Bump `HOOK_PROTOCOL_VERSION` when changing hook RPC types.
