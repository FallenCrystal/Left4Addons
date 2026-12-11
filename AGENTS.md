# AGENTS.md

Left4Addons v2: L4D2 addon manager (Tauri + React, Rust workspace).

> [!IMPORTANT]
> Every component has its own `AGENTS.md` (`src/`, `src-catalog/`, `src-tauri/`, `crates/*/`, `docs/`). Read the nearest one before editing files there.

Architecture and API contracts: [docs/README.md](docs/README.md). Full workflow, testing and commit details: [docs/guides/contributing.md](docs/guides/contributing.md).

## Verify (repo root)

- `npm ci`, then `npm run lint && npm run typecheck && npm test`
- `cargo fmt --all` and `cargo clippy --all-targets -- -D warnings`
- `cargo test` (default crates); other crates: see their `AGENTS.md`

## Style

- Rust: 4 spaces, rustfmt, `snake_case` / `PascalCase`. TS: 2 spaces, single quotes, `PascalCase` components, `camelCase` functions.
- Tests must not depend on Steam or external services: use mocks, temp dirs/VPKs and local HTTP fixtures.

## Commits

- Conventional Commits (`type(scope): subject`), with a body explaining what changed and why.
- Each commit ends with one `Model:` trailer per model involved, with roles and a short sentence, e.g. `Model: GPT 6.2 Sol (review,edit) - reviewed and fixed the sync loop`. Do not fill with tool name only (e.g. `Antigravity`, `Codex`). If you don't know who you are, Ask user which model they are using.
- If uncommitted changes were not made by you (the committing model), ask the user before committing them.
- No local GPG key exists on this machine: when `gh` is available, create signed commits through the GraphQL `createCommitOnBranch` mutation (see the contributing guide).
