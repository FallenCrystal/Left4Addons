# 贡献与开发流程指南

本指南收纳从根目录 `AGENTS.md` 移出的详细规则。各组件的局部规则见其目录下的 `AGENTS.md`。

## 1. 目录与职责

| 目录 | 职责 |
| --- | --- |
| `src/` | 桌面端 React/TypeScript UI；IPC 调用集中在 `src/api/ipc.ts` |
| `src-catalog/` | `l4a-server` 管理控制台 (`/admin/`)，构建产物输出到 `crates/l4a-server/web-dist` |
| `src-tauri/` | 桌面薄壳：初始化引擎、转发 IPC 命令；图标在 `src-tauri/icons/` |
| `crates/l4a-core/` | 应用逻辑、镜像路由、Steam 集成、创意工坊 Provider、本地 SQLite |
| `crates/l4a-protocol/` | 共享 DTO 与事件 |
| `crates/l4a-logging/` | 日志初始化、网络/进程审计 |
| `crates/l4a-vpk/` | VPK 解析与写入 |
| `crates/l4a-server/` | 独立 Axum/SQLite Catalog 服务 (含 MCP) |
| `crates/l4a-steam-bridge/` | Steamworks C-ABI cdylib |
| `crates/l4a-game-hook/` | `-insecure` 游戏实例 32 位热插拔 Hook |

静态资源位于 `src/assets/` 与 `public/`，截图位于 `../preview`。Crate 边界与依赖 DAG 见 [01-overview.md](../architecture/01-overview.md)。

## 2. 构建与开发命令

均在仓库根目录执行：

```bash
npm ci                      # 按 lockfile 安装依赖
npm run dev                 # 浏览器预览 (无 IPC，使用 previewStore 模拟)
npm run tauri:dev           # 带 IPC 的桌面端
npm run build               # 前端构建到 dist/
npm run tauri:build         # 桌面端打包
npm run catalog:dev         # 管理控制台开发服务器 (代理到 127.0.0.1:8787)
npm run catalog:build       # 构建控制台并嵌入 l4a-server
cargo run -p l4a-server -- --config ./catalog.toml   # 本地 Catalog 服务 http://127.0.0.1:8787
```

## 3. 校验矩阵

与 CI (`.github/workflows/ci.yml`，PR 到 `v2` 自动运行并由 `.github/workflows/release.yml` 复用；纯文档改动自动跳过) 保持一致：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude l4a-tauri --all-targets --locked -- -D warnings
npm run lint && npm run typecheck && npm test && npm run build && npm run catalog:build
cargo test --workspace --exclude l4a-tauri --exclude l4a-steam-bridge --locked
npm run build && cargo check --target x86_64-pc-windows-gnu -p l4a-tauri   # Linux 上交叉检查桌面薄壳
```

## 4. 测试约定

- Rust 单元测试与代码同文件/同目录；集成测试放在 crate 的 `tests/`，命名如 `engine_integration.rs`。
- Vitest 测试与被测模块放在一起，如 `src/api/ipc.test.ts`。
- 使用 `MockSteamBridge`、`tempfile` 临时目录、`l4a_vpk::write_vpk()` 现场构造 VPK、本地 HTTP fixture；测试不得依赖 Steam 或外部服务。
- 无数值覆盖率门槛。详见 [08-testing-strategy.md](../architecture/08-testing-strategy.md)。

## 5. 提交规范

### 5.1 提交信息

- 标题使用 Conventional Commits，可带 scope，例如 `fix(security): enhance security hardening and CSP image loading`。
- 正文需适当详细：说明改了什么、为什么改、影响范围，以及运行过的验证命令。
- 末尾为参与的每个模型追加一行 `Model:` trailer，格式为 `Model: <模型名> (<角色>) - <简短说明>`。角色用逗号分隔，常用值：`edit` / `noedit` (是否修改了代码)、`review`、`commit`。

```text
docs(agents): slim root AGENTS.md and add per-component guides

<说明改动内容、原因与验证方式>

Model: GPT 6.2 Sol (review,edit) - reviewed the diff and fixed wording
Model: Gemini 4 Hydrogen (commit,noedit) - created the signed commit and pushed
```

- 若工作区中存在不是由当前提交模型编辑的未提交更改，先询问用户如何处理，再提交。

### 5.2 签名提交 (GraphQL)

本机没有 GPG 密钥。`gh` 可用时，通过 GraphQL `createCommitOnBranch` 让 GitHub 生成已验证 (Verified) 的签名提交：

```bash
set -euo pipefail
BRANCH=$(git branch --show-current)
REPO=$(gh repo view --json nameWithOwner -q .nameWithOwner)
git fetch origin "$BRANCH"
HEAD_OID=$(git rev-parse "origin/$BRANCH")   # 本地不能有未推送的提交
TMP=$(mktemp -d)

# 收集新增/修改 (含未跟踪文件) 与删除的文件
git ls-files -m -o --exclude-standard | sort -u | while read -r f; do
  [ -f "$f" ] || continue
  base64 -w0 "$f" > "$TMP/b64"
  jq -n --arg p "$f" --rawfile c "$TMP/b64" '{path: $p, contents: $c}'
done | jq -s . > "$TMP/add.json"
git ls-files -d | jq -R '{path: .}' | jq -s . > "$TMP/del.json"

# 标题写入变量，正文 (含 Model trailer) 写入 $TMP/body.txt
HEADLINE='docs(agents): ...'
jq -n --arg repo "$REPO" --arg branch "$BRANCH" --arg oid "$HEAD_OID" \
  --arg headline "$HEADLINE" --rawfile body "$TMP/body.txt" \
  --slurpfile add "$TMP/add.json" --slurpfile del "$TMP/del.json" \
  '{query: "mutation($input: CreateCommitOnBranchInput!) { createCommitOnBranch(input: $input) { commit { oid url } } }",
    variables: {input: {branch: {repositoryNameWithOwner: $repo, branchName: $branch},
      expectedHeadOid: $oid, message: {headline: $headline, body: $body},
      fileChanges: {additions: $add[0], deletions: $del[0]}}}}' > "$TMP/req.json"
gh api graphql --input "$TMP/req.json"

# 同步本地分支 (工作区内容已与远端一致)
git fetch origin "$BRANCH" && git reset --hard "origin/$BRANCH"
```

注意：该接口直接推送到远端分支，提交作者为 `gh` 登录的账号；新文件模式固定为 `100644`，不会保留可执行位。

## 6. Pull Request

- 概述行为变化，列出验证命令，关联相关 issue。
- 可见 UI 变化需附截图。
