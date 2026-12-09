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

1. 参考 [配置示例](../../crates/l4a-server/catalog.example.toml) 设置 `[mcp].origin` 为用户实际访问的 HTTPS 源，例如 `https://catalog.example.com`。反向代理需将 `/mcp`、`/mcp/oauth/*` 和 OAuth 的 `/.well-known/*` 请求转发到 Catalog，并保留配置中的公开 `Host`，透传 `Authorization`、`MCP-Protocol-Version`、`Mcp-Method` 和 `Mcp-Name`。关闭这些路径的代理缓存及授权请求、响应内容日志。同机 Caddy 可设 `[mcp].trusted_proxy_ips = ["127.0.0.1"]`。只填写直连且会正确补写 `X-Forwarded-For` 的代理地址，Catalog 从代理链右侧识别客户端 IP。默认按 TCP 对端 IP 计数。每个来源最多占用 16 个待确认或待兑换授权位。
2. 给支持手工设置 OAuth 客户端 ID 的 MCP 客户端预置 ID 和回调 URI。客户端连接 `https://catalog.example.com/mcp`，使用 Authorization Code + PKCE S256。HTTPS 回调要求完整匹配。原生客户端使用回环 IP 的 HTTP 回调时，允许客户端选择端口，主机、路径和查询仍需匹配。仅支持动态登记的客户端无法用此配置接入。
3. 如需专用访问，在运维机生成一个高熵随机 token，通过安全渠道交给用户，将摘要写入 `[mcp.tokens.<id>].token_sha256`。以下示例使用 Bash、OpenSSL 和 `sha256sum`。客户端进入 OAuth 页面时，由用户输入专用 token。确认或取消授权后，点击页面上的「继续」返回客户端。

   ```bash
   openssl rand -hex 32
   read -rs -p '专用 token: ' catalog_token; printf '\n'
   printf '%s' "$catalog_token" | sha256sum
   unset catalog_token
   ```

4. 设定 `[mcp].enabled = true` 并重启。可选的 `[mcp.public].enabled = true` 允许访问者在授权页点击确认，自行取得 Public 授权。Public 默认关闭。使用专用 token 时，删除或更换摘要并重启可撤销旧授权。

| 默认限制 | Public | 每个专用 token |
| --- | --- | --- |
| 每 60 秒 / 每 300 秒 | 10 / 30 次 | 30 / 100 次 |
| 每页 / 最大页码 | 10 条 / 20 页 | 20 条 / 20 页 |
| Steam Hybrid | 关闭 | 关闭 |
| 下载图片 | 关闭 | 关闭，可单独启用 |

`quotas` 可替换为多个滚动窗口，所有窗口同时有余额才会运行工具。三种工具共享额度，超额会提供 `retryAfterSeconds`。Public 每次重新授权拥有独立额度。专用 token 的所有授权共用同一额度。Access token 可复用 1 小时，轮换 refresh token 可在 7 天内续期。每份授权最多轮换 256 次，两次轮换至少间隔 60 秒。间隔内提前请求会收到 `429` 和 `Retry-After`。重连和续期沿用原额度。授权和计数存于单实例内存，重启后需要重新授权。

`catalog_search` 和 `catalog_get_item` 默认查询本地公开目录。搜索排序 `trend` 和 `toprated` 需要 Steam 排名，无法取得排名时返回 `sort_unavailable`。显式打开 `allow_hybrid` 后，Steam 访问仍受 `search.enable_hybrid_search` 和 `sync.enable_read_through` 的对应设置约束。`catalog_get_image` 通过 `workshopId` 和可选的 `imageIndex` 读取已收录条目的封面或画廊图，序号从 0 开始。仅启用图片权限的专用 token 能调用该工具。详情工具会为这些 token 返回 `previewCount`。单图默认限 2 MiB，服务端以 MCP 图片内容返回。

---

## 四、Web 管理控制台 (`GET /admin/`)

通过 HTTPS 反向代理访问 `/admin/` 时，管理员会话 Cookie 默认带 `Secure`。本地通过 `http://127.0.0.1:8787/admin/` 开发时，可在 `[admin]` 中显式设置 `allow_insecure_http = true`，使浏览器在 HTTP 上保留会话。

登录控制台后可执行：

1. **总览与同步引擎**：查看缓存命中/下架统计、按 Workshop ID 或链接手动预热抓取、立即触发增量同步、开启或重置全量工坊游标回填、在线调整 TTL 与轮询间隔（自动写回 `catalog.toml`）。
2. **SteamKit 账号会话**：支持通过 **Steam 手机令牌扫码**、**账号密码 + Steam Guard** 或 **Refresh Token** 登录普通 Steam 账号，登录态自动持久化为 `refresh_token`，也可随时一键切回匿名会话。
3. **工坊缓存库与人工覆写**：按关键词/标签/状态检索缓存、查看画廊与历史版本时间线、强制从 Steam CM 重刷单条直链，或对已下架模组配置人工覆写与锁定保护。
4. **内容过滤模型**：实时查看 `ManagedPython` / `UpstreamHttp` 推理服务状态与缓存命中率，一键应用预设（推荐均衡、严格高召回、宽松防误伤、仅擦边 NSFW、仅重口血腥、轻量低占用）或微调校准权重并写回 `catalog.toml`，以及通过**在线概率试算沙盒**输入工坊 ID 或自定义文本检验分项敏感度概率。
5. **安全与审计**：在线修改控制台管理员密码、审阅下架墓碑、过滤配置变更与人工操作审计记录。

---

## 五、在桌面客户端中接入

1. 打开 Left4Addons 桌面端 **设置 -> 数据源与 SDK**；
2. 在 **Catalog Server 地址** 填入服务地址（如 `https://catalog.example.com`）；
3. 将 `Catalog Server` 排在 **数据源优先级** 第一位，并可按需开启 **禁用 Steamworks SDK**。
