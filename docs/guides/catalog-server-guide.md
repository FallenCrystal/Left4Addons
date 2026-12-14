# Catalog Server (`l4a-server`) 介绍与部署指南

`l4a-server` 是 Left4Addons v2 中可独立自托管的 **SteamKit CM 创意工坊缓存下发服务**。它在服务端使用纯 Rust 实现的 Steam 客户端协议 (`steam-vent`) 直接拉取并缓存《求生之路 2》模组元数据、前置依赖、合集成员、画廊预览图与 `.vpk` 下载直链 (`file_url`)，让桌面客户端无需挂载受 VAC 限制的 Steamworks SDK 即可获得完整工坊能力。

---

## 一、核心架构与优势

```mermaid
flowchart LR
    Clients["Left4Addons 桌面客户端\n(无需启用 Steamworks SDK)"] -- "HTTP/HTTPS 查询与直链获取" --> Server["l4a-server\n(Axum + SQLite WAL + React 控制台)"]
    Server -- "纯协议层 SteamKit CM\n(GetDetails / QueryFiles)" --> SteamCM["Steam CM 服务器集群"]
    Clients -- "断点续传下载 .vpk" --> SteamCDN["Steam UGC CDN"]
```

1. **彻底规避客户端 VAC 冲突**：客户端只需将 `Catalog Server` 置于数据源首位，即可关闭本地 Steamworks SDK，直接从 Catalog 获取依赖拓扑与下载直链。
2. **无需环境变量与 API Key**：默认通过匿名 Steam CM 会话即可拉取 `file_url`；首次运行自动生成 `catalog.toml` 与随机强管理员密码。
3. **`file_url` 自动保鲜与首页隔离**：增量轮询与全量回填维护公开工坊目录，后台按 ID 分批复核已收录条目，按 ID 查询或下载时按 `item_ttl_secs` 触发穿透重刷；仅由客户端按 ID 穿透拉取的条目只保留在缓存中，不会污染公开工坊首页，且已收录目录条目不会在 TTL 到期后从首页消失。控制台可检索完整缓存。
4. **下架墓碑保护**：上游模组下架时保留已归档的历史元数据并清除下载直链。私密或不可用条目的公开缓存仅保留墓碑信息。

---

## 二、`catalog.toml` 配置文件详解

`l4a-server` 通过 `--config <PATH>`（默认 `./catalog.toml`）加载配置。文件不存在或缺少 `[admin].password` 时，服务会生成、保存并在控制台打印初始管理员密码（明文不会写入日志文件）。Unix 上新写入的配置与 Steam Guard 数据使用 `0600` 权限。

运行日志默认写入配置文件所在目录下的 `logs/l4a-server.YYYY-MM-DD.log`，按天滚动；可用 `--log-dir` / `L4A_SERVER_LOG_DIR` 更改目录、`--log-keep` / `L4A_SERVER_LOG_KEEP` 调整保留数量，详见 [日志系统指南](./logging.md)。

完整配置模板参见 [`crates/l4a-server/catalog.example.toml`](../../crates/l4a-server/catalog.example.toml)：

```toml
[server]
bind = "127.0.0.1:8787"
db_path = "./l4a-catalog.db"
db_read_pool_size = 3

[admin]
username = "admin"
password = "cat_auto_generated_strong_password"
session_ttl_hours = 168
allow_insecure_http = false # 仅本地 HTTP 开发时设为 true

[steam]
app_id = 550
mode = "anonymous" # 或在 Web 控制台中扫码登录自动切换为 "account"
guard_data_path = "./steam-guard.json"
request_concurrency = 4

[sync]
enable_read_through = true
item_ttl_secs = 900
listing_recheck_ttl_secs = 86400
enable_incremental_sync = true
incremental_interval_secs = 180
incremental_pages_per_tick = 2
enable_backfill = false
backfill_interval_secs = 15
backfill_batch_size = 50

[search]
default_source = "steam" # "steam" | "catalog"
default_language = "english"
steam_timeout_ms = 4500
cache_ttl_secs = 60
cache_steam_results = true
```

新建配置使用 `listing_recheck_ttl_secs = 86400`。升级旧配置时，如果缺少该字段，目录可见性复查沿用原有的 `item_ttl_secs`。

`[search]` 配置项控制公开搜索接口 `GET /api/v1/items/search` 及 MCP 搜索工具的默认检索通道：

- `default_source`：公开搜索与 MCP 在调用方未显式传入 `source` 时使用的默认搜索源，支持 `"steam"`（默认，单页直查 Steam CM 并在失败/超时时回退 `catalog-fallback`）或 `"catalog"`（纯本地 SQLite FTS5 索引）。调用方始终可按需传入 `source=steam` 或 `source=catalog` 覆盖默认值。升级旧配置时，若存在 `enable_hybrid_search = false` 且未设置 `default_source`，启动加载会自动映射为 `default_source = "catalog"`，旧键会在下次保存配置时清理。
- `default_language`：当 `steam` 通道请求既未传 `?lang=` 也未携带有效的 `Accept-Language` 时使用的 Steam 语言（如 `english`、`schinese`、`tchinese`）。
- `steam_timeout_ms`：单次 Steam 检索等待 Steam CM 的超时预算（毫秒，范围 `500..=15000`）。
- `cache_ttl_secs`：Steam 搜索结果页在内存中的短缓存 TTL（秒，范围 `0..=3600`；`0` 表示禁用）。
- `cache_steam_results` 控制公开条目的异步暖缓存，加快后续 `GET /items/{id}` 与下载解析。写入 Steam 确认的可见性限制始终生效。

---

## 三、构建与部署方案

> [!TIP]
> 每个 [Pre-release](https://github.com/FallenCrystal/Left4Addons/releases) 均附带已内嵌控制台的预编译包：`left4addons-catalog-<tag>-linux-x64.tar.gz`（musl 静态链接，任意 x86_64 Linux 可直接运行）与 `left4addons-catalog-<tag>-win-x64.zip`（静态 CRT，无需 VC++ 运行库）。解压后即可跳过下方编译步骤，直接从第 2 步安装二进制。

### 方案 A：源码编译与 Systemd 部署

```bash
# 1. 构建 Catalog React 控制台静态产物并编译 Release 二进制
npm ci
npm run catalog:build
cargo build --release -p l4a-server

# 2. 安装二进制与数据目录
sudo cp target/release/l4a-server /usr/local/bin/l4a-server
sudo useradd --system --no-create-home --shell /usr/sbin/nologin l4a
sudo mkdir -p /var/lib/l4a-server
sudo chown -R l4a:l4a /var/lib/l4a-server
```

创建 `/etc/systemd/system/l4a-server.service`：

```ini
[Unit]
Description=Left4Addons SteamKit Catalog Server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=l4a
Group=l4a
WorkingDirectory=/var/lib/l4a-server
ExecStart=/usr/local/bin/l4a-server --config /var/lib/l4a-server/catalog.toml
Restart=always
RestartSec=5s
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/lib/l4a-server
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
```

启动后通过 `sudo journalctl -u l4a-server -n 30` 查看首次自动生成的管理员密码（或查看 `/var/lib/l4a-server/catalog.toml`）。

### 方案 B：Caddy / Nginx HTTPS 反向代理

在公网环境中建议使用 Caddy 或 Nginx 提供 HTTPS（桌面客户端默认启用“仅允许安全的 HTTPS 连接”）：

```caddy
catalog.example.com {
    encode gzip zstd
    reverse_proxy 127.0.0.1:8787
}
```

### Catalog MCP（可选）

最省心的方式是直接登录 Web 管理控制台（`/admin/` -> **MCP 接入**），在界面里开启服务、自动带入当前 HTTPS 域名、决定是否开放看图工具、自定义 AI 指引并复制客户端配置——**保存后立即热生效，无需重启服务**。

MCP 作为公开 Catalog API 的轻量工具包装暴露在 `/mcp` 上：**不再要求鉴权、不签发专用 Token、也不再弹出 OAuth 授权确认页**。对于要求走 OAuth 流程的 MCP 客户端（如 Gemini / Claude / Cursor / VS Code 等），服务端会通过无状态 OAuth 短路（Discovery + `/mcp/oauth/register` + `/mcp/oauth/authorize` 直接 303 重定向 + `/mcp/oauth/token`）自动完成握手。

#### 3 步快速开始（以 TOML 配置为例）

1. **最小配置**：
   编辑 `catalog.toml` 中的 `[mcp]` 表：

   ```toml
   [mcp]
   enabled = true
   origin = "https://catalog.example.com"
   allow_images = false  # 是否暴露 catalog_get_image 看图工具
   max_results = 20      # 单页最多返回条数（1..=100）
   max_page = 20         # 最大翻页页码（> 0）
   image_max_bytes = 2097152 # 单张图片大小上限（默认 2 MiB）
   ```

   （若升级自旧版本，残留的 `allow_hybrid`、`[mcp.public]`、`[mcp.clients.*]`、`[mcp.tokens.*]`、`allow_dynamic_client_registration` 等字段会在启动加载时被安全忽略，并在下次保存配置时自动清理。）

2. **在 AI 客户端里接入**：
   - **OAuth / 远程 URL 客户端**：直接填写远程 MCP 地址 `https://catalog.example.com/mcp`，若客户端要求填写 OAuth 参数，将 `Client ID` 和 `Client Secret` 留空即可自动完成动态注册与无感短路重定向。
   - **直连 JSON 配置**：

     ```json
     {
       "mcpServers": {
         "left4addons-catalog": {
           "url": "https://catalog.example.com/mcp"
         }
       }
     }
     ```

3. **反向代理要求**：
   - **Caddy** 使用上方 `reverse_proxy 127.0.0.1:8787` 即可开箱工作（自动保留公开 `Host`）。
   - **Nginx** 需将 `/mcp`、`/mcp/oauth/*` 与 `/.well-known/*` 转发到 Catalog，保留公开 `Host`、透传 `MCP-Protocol-Version` / `Mcp-Method` / `Mcp-Name`，并关闭缓冲与缓存。

#### 进阶配置：自定义服务名、全局指引与工具说明

- **自定义显示名称与 AI 引导（ToolSpec）**：通过 `[mcp].server_name` 可修改 MCP 握手展示名；通过 `[mcp].instructions` 和 `[mcp.tool_descriptions]`（或在 `/admin/` -> **MCP 接入** 中在线编辑热生效）可自定义下发给 AI 的全局指引与三个工具的描述。留空时默认内置 L4D2 工坊最佳实践（提醒 AI 不要空搜照搬第 1 页老图与多卷分包、优先用具体中英文关键词或合集核验，并结合 `fileSize` 与 `descriptionSnippet` 过滤乱打标签的条目）。

#### 工具能力与 OAuth 兼容说明

- **无状态兼容**：`ANY /mcp` 对任何直连或携带任意 `Authorization` 请求头的客户端一视同仁（会在内部剥离请求中的 `Authorization` 与 `Cookie`）；`POST /mcp/oauth/register` 接收合法的 HTTPS 或回环 HTTP `redirect_uris` 返回 `201 Created`；`GET /mcp/oauth/authorize` 在校验安全的 `redirect_uri` 后立即 `303 See Other` 重定向回客户端并附带 `Referrer-Policy: no-referrer`；`POST /mcp/oauth/token` 无状态返回临时 `access_token`。
- **工具行为**：`catalog_search`、`catalog_get_item` 与 `catalog_get_image` 均遵循 `[search].default_source`，且都支持传入可选参数 `source`（`"steam"` 或 `"catalog"`，别名 `searchSource`）按需指定本次搜索源。`catalog_search` 会在结构化响应中返回实际执行的 `source` 与 `mode`；`trend` 与 `toprated` 排序要求走 `steam` 通道且上游可用，否则返回 `sort_unavailable`；显式指定 `source: "steam"` 时若 Steam 不可用会严格返回 `search_unavailable` / `lookup_unavailable` 而不回退本地。仅当 `[mcp].allow_images = true` 时才向工具列表暴露 `catalog_get_image`（支持按 `workshopId` + `imageIndex` 或直接传 Steam CDN `url` 从 Steam 拉取图片返回），默认单图上限 `2 MiB`（可在 `1 B..=16 MiB` 间配置）。

---

## 四、Web 管理控制台 (`GET /admin/`)

通过 HTTPS 反向代理访问 `/admin/` 时，管理员会话 Cookie 默认带 `Secure`。本地通过 `http://127.0.0.1:8787/admin/` 开发时，可在 `[admin]` 中显式设置 `allow_insecure_http = true`，使浏览器在 HTTP 上保留会话。

登录控制台后可执行：

1. **总览与同步引擎**：查看缓存命中/下架统计、按 Workshop ID 或链接手动预热抓取、立即触发增量同步、开启或重置全量工坊游标回填、在线调整 TTL 与轮询间隔（自动写回 `catalog.toml`）。
2. **SteamKit 账号会话**：支持通过 **Steam 手机令牌扫码**、**账号密码 + Steam Guard** 或 **Refresh Token** 登录普通 Steam 账号，登录态自动持久化为 `refresh_token`，也可随时一键切回匿名会话。
3. **工坊缓存库与人工覆写**：按关键词/标签/状态检索缓存、查看画廊与历史版本时间线、强制从 Steam CM 重刷单条直链，或对已下架模组配置人工覆写与锁定保护。
4. **MCP 接入与 AI 引导**：在线开关 MCP 服务、自动带入当前 HTTPS 域名、统一配置是否暴露看图 (`allow_images`)、调整每页条数/最大页码/图片体积上限、自定义服务名 / 全局引导 (`instructions`) / 工具描述，并一键复制客户端 JSON 与反代配置片段，所有改动立即热生效并记录审计日志。
5. **安全与审计**：在线修改控制台管理员密码、审阅下架墓碑与人工操作审计记录。

---

## 五、在桌面客户端中接入

1. 打开 Left4Addons 桌面端 **设置 -> 数据源与 SDK**；
2. 在 **Catalog Server 地址** 填入服务地址（如 `https://catalog.example.com`）；
3. 将 `Catalog Server` 排在 **数据源优先级** 第一位，并可按需开启 **禁用 Steamworks SDK**。
