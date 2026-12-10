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

运行日志默认写入配置文件所在目录下的 `logs/latest.log`，每次启动会把上一会话日志压缩为 `l4a-server-YYYY-MM-DD_HH-MM-SS.tar.gz`；可用 `--log-dir` / `L4A_SERVER_LOG_DIR` 更改目录、`--log-keep` / `L4A_SERVER_LOG_KEEP` 调整保留数量，详见 [日志系统指南](./logging.md)。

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
enable_hybrid_search = true
default_language = "english"
steam_timeout_ms = 4500
cache_ttl_secs = 60
cache_steam_results = true

[filter]
enabled = false
backend = "managed_python" # 或 "upstream_http"
# deploy_dir = "./Left4Filters"
# python_bin = "/opt/left4filters/.venv/bin/python"
# upstream_url = "http://127.0.0.1:8090"
cache_ttl_secs = 3600
threads = 4
enable_text = true
enable_image = true
max_images = 2
gallery_aggregation = "max" # "max" | "top2_mean" | "mean"
gore_weight = 1.0
nsfw_weight = 1.0
temperature = 1.0
bias = 0.0
```

新建配置使用 `listing_recheck_ttl_secs = 86400`。升级旧配置时，如果缺少该字段，目录可见性复查沿用原有的 `item_ttl_secs`。

`[search]` 配置项控制公开搜索接口 `GET /api/v1/items/search` 的混合检索行为：

- `enable_hybrid_search`：开启后将 Steam CM 实时检索与本地 FTS5 索引混合（支持按请求语言调整结果，并在 Steam 超时或不可达时自动回退至本地索引）。
- `default_language`：当请求既未传 `?lang=` 也未携带有效的 `Accept-Language` 时使用的 Steam 语言（如 `english`、`schinese`、`tchinese`）。
- `steam_timeout_ms`：单次混合检索等待 Steam CM 的超时预算（毫秒，范围 `500..=15000`）。
- `cache_ttl_secs`：Steam 搜索结果页在内存中的短缓存 TTL（秒，范围 `0..=3600`；`0` 表示禁用）。
- `cache_steam_results` 控制公开条目的异步暖缓存，加快后续 `GET /items/{id}` 与下载解析。写入 Steam 确认的可见性限制始终生效。

`[filter]` 配置项控制可选的内容敏感度概率推理接口（`GET /api/v1/filter/info` 与 `POST /api/v1/filter/predict`）：

- **双后端模式 (`backend`)**：`managed_python` 由 `l4a-server` 自动将内嵌 HTTP 运行脚本挂载到您部署的 `Left4Filters` 目录（`deploy_dir`，可选指定 `python_bin` 虚拟环境解释器），支持热更新参数与进程退出守护；`upstream_http` 则连接外部独立的推理服务地址 (`upstream_url`)。
- **托管运行路径**：在主机上的 `catalog.toml` 中设置 `deploy_dir` 和 `python_bin`，然后重启 Catalog 服务以加载路径。Web 控制台只读显示这两项。
- **严格的职责与安全边界**：Catalog 过滤接口**仅返回连续校准概率 (`FilterProbabilities`)**，**绝不调用任何外部大语言模型 (LLM)**；模型参数（`threads`、`enable_text`、`enable_image`、`max_images`、`gallery_aggregation`、`gore_weight`、`nsfw_weight`、`temperature`、`bias`）仅允许由服务端 `catalog.toml` 或管理员控制台修改，公开请求无法覆盖参数；远程图片拉取严格限制于受信任的 Steam CDN HTTPS 域名白名单以防御 SSRF。

---

## 三、构建与部署方案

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

最省心的方式是直接登录 Web 管理控制台（`/admin/` -> **MCP 接入**），在界面里开启服务、自动带入当前 HTTPS 域名、一键生成专用 Token 并复制客户端配置——**保存后立即热生效，无需重启服务**。

#### 3 步快速开始（以 TOML 配置为例）

1. **最小配置（面向 Gemini / Claude / Cursor / VS Code 等支持 OAuth 的客户端）**：
   默认开启 **OAuth 动态客户端注册（DCR）**，不再需要手填 `[mcp.clients]` 或查回调地址。请编辑 `catalog.toml` 中已有的 `[mcp]` 和 `[mcp.public]` 表，仅在对应表缺失时添加：

   ```toml
   [mcp]
   enabled = true
   origin = "https://catalog.example.com"
   trusted_proxy_ips = ["127.0.0.1"] # 反代与 Catalog 同机时填写

   [mcp.public]
   enabled = true # 允许访客免密公开只读；若只想自用，可关闭并在控制台生成专用 Token
   ```

2. **在 AI 客户端里接入**：
   - **OAuth 接入（推荐）**：填写远程 MCP 地址 `https://catalog.example.com/mcp`，**OAuth Client ID 和 Client Secret 均留空**，点击连接后在浏览器弹出的授权页确认（或输入管理员分发的专用 Token）即可。
   - **静态 Bearer 直连（适合 JSON 配置 / CLI / 自用）**：在控制台创建一个勾选「允许静态 Bearer 直连」的专用 Token（对应 TOML 中 `allow_direct_bearer = true`），将生成的配置粘贴到客户端即可，无需浏览器授权且重启服务后无需重连：

     ```json
     {
       "mcpServers": {
         "left4addons-catalog": {
           "url": "https://catalog.example.com/mcp",
           "headers": {
             "Authorization": "Bearer l4amcp_..."
           }
         }
       }
     }
     ```

3. **反向代理要求**：
   - **Caddy** 使用上方 `reverse_proxy 127.0.0.1:8787` 即可开箱工作（自动保留公开 `Host` 与 `X-Forwarded-For`）。
   - **Nginx** 需将 `/mcp`、`/mcp/oauth/*` 与 `/.well-known/*` 转发到 Catalog，保留公开 `Host`、透传 `X-Forwarded-For` / `Authorization` / `MCP-Protocol-Version` / `Mcp-Method` / `Mcp-Name`，并关闭缓冲、缓存及请求/响应体日志。

#### 进阶配置：自定义 ToolSpec、静态白名单与专用 Token

- **自定义显示名称与 AI 引导（ToolSpec）**：通过 `[mcp].server_name` 可修改授权页品牌标题与 MCP 握手标题；通过 `[mcp].instructions` 和 `[mcp.tool_descriptions]`（或在 `/admin/` -> **MCP 接入** 中在线编辑热生效）可自定义下发给 AI 的全局指引与三个工具的描述。留空时默认内置 L4D2 工坊最佳实践（提醒 AI 不要空搜照搬第 1 页老图与多卷分包、优先用具体中英文关键词或合集核验，并结合 `fileSize` 与 `descriptionSnippet` 过滤乱打标签的条目）。
- **关闭 DCR 改用静态客户端白名单**：将 `[mcp].allow_dynamic_client_registration = false` 并在 `[mcp.clients.<id>]` 配置 `redirect_uris`（支持可选 `name` 作为授权页友好显示名）。客户端需填入对应的 `Client ID`，**`Client Secret` 留空**（PKCE S256 公开客户端无密钥）。HTTPS 回调要求完整匹配；回环 HTTP 回调（`http://127.0.0.1`、`http://[::1]`、`http://localhost`）允许动态端口。
- **命令行手工生成专用 Token 摘要**（若不使用控制台的一键生成）：

  ```bash
  openssl rand -hex 32
  read -rs -p '专用 token: ' catalog_token; printf '\n'
  printf '%s' "$catalog_token" | sha256sum
  unset catalog_token
  ```

#### 限流、工具能力与安全边界

| 默认限制 | Public | 每个专用 Token |
| --- | --- | --- |
| 每 60 秒 / 每 300 秒 | 10 / 30 次 | 30 / 100 次 |
| 每页 / 最大页码 | 10 条 / 20 页 | 20 条 / 20 页 |
| Steam Hybrid | 关闭 | 关闭（可单独启用） |
| 读取预览图 | 关闭 | 关闭（可单独启用） |
| 静态 Bearer 直连 | 不适用 | 关闭（可单独启用） |

- `quotas` 支持多个滚动窗口，所有窗口同时有余额才会执行工具，超额返回 `retryAfterSeconds`。三种工具共享额度：Public 每次重新授权独立计数；专用 Token（含其 OAuth 会话与静态 Bearer 直连）共用同一额度。
- Access token 有效期 1 小时，轮换 refresh token 最长 7 天（最多轮换 256 次，间隔不少于 60 秒）。在控制台修改非破坏性配置会自动保留仍有效的会话；轮换/删除 Token、关闭 Public 或点击「吊销全部会话」会立即吊销对应授权。
- DCR 注册端点 `/mcp/oauth/register` 与授权会话均受单源 IP 频控和有界 LRU 池保护（每来源最多 16 个动态客户端 / 16 个待确认授权位，300 秒内最多 10 次 DCR 注册），仅接受 `token_endpoint_auth_method = "none"` 与 HTTPS/回环回调地址。 客户端省略 `grant_types` 时仅启用 `authorization_code`，需显式请求 `refresh_token` 才会签发刷新令牌。
- `catalog_search` 与 `catalog_get_item` 默认查询本地公开目录（`catalog_get_item` 默认返回受信任的 Steam CDN 封面 `previewUrl` 与画廊 `galleryUrls`）；`trend` 与 `toprated` 排序依赖 Steam 实时排名，未启用或不可用时返回 `sort_unavailable`。显式打开 `allow_hybrid` 后仍受 `search.enable_hybrid_search` 和 `sync.enable_read_through` 约束。`catalog_get_image` 仅对启用图片权限的专用 Token 开放（支持按 `workshopId` + `imageIndex` 或直接传 Steam CDN `url` 从 Steam 请求图片并通过工具调用返回图片内容），默认单图上限 2 MiB。

---

## 四、Web 管理控制台 (`GET /admin/`)

通过 HTTPS 反向代理访问 `/admin/` 时，管理员会话 Cookie 默认带 `Secure`。本地通过 `http://127.0.0.1:8787/admin/` 开发时，可在 `[admin]` 中显式设置 `allow_insecure_http = true`，使浏览器在 HTTP 上保留会话。

登录控制台后可执行：

1. **总览与同步引擎**：查看缓存命中/下架统计、按 Workshop ID 或链接手动预热抓取、立即触发增量同步、开启或重置全量工坊游标回填、在线调整 TTL 与轮询间隔（自动写回 `catalog.toml`）。
2. **SteamKit 账号会话**：支持通过 **Steam 手机令牌扫码**、**账号密码 + Steam Guard** 或 **Refresh Token** 登录普通 Steam 账号，登录态自动持久化为 `refresh_token`，也可随时一键切回匿名会话。
3. **工坊缓存库与人工覆写**：按关键词/标签/状态检索缓存、查看画廊与历史版本时间线、强制从 Steam CM 重刷单条直链，或对已下架模组配置人工覆写与锁定保护。
4. **内容过滤模型**：实时查看 `ManagedPython` / `UpstreamHttp` 推理服务状态与缓存命中率，一键应用预设（推荐均衡、严格高召回、宽松防误伤、仅擦边 NSFW、仅重口血腥、轻量低占用）或微调校准权重并写回 `catalog.toml`，以及通过**在线概率试算沙盒**输入工坊 ID 或自定义文本检验分项敏感度概率。
5. **MCP 接入与 OAuth 授权**：在线开关 MCP 服务、自动带入当前 HTTPS 域名、开关动态客户端注册（DCR）、一键签发/轮换/吊销专用 Token（支持静态 Bearer 直连）、管理静态客户端与友好显示名、复制开箱即用的客户端接入配置与反代片段，所有改动立即热生效并记录审计日志。
6. **安全与审计**：在线修改控制台管理员密码、审阅下架墓碑、过滤配置变更与人工操作审计记录。

---

## 五、在桌面客户端中接入

1. 打开 Left4Addons 桌面端 **设置 -> 数据源与 SDK**；
2. 在 **Catalog Server 地址** 填入服务地址（如 `https://catalog.example.com`）；
3. 将 `Catalog Server` 排在 **数据源优先级** 第一位，并可按需开启 **禁用 Steamworks SDK**。
