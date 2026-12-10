<div align="center">

<p>
  <a href="https://github.com/FallenCrystal/Left4Addons/releases"><img src="https://img.shields.io/github/v/release/FallenCrystal/Left4Addons?include_prereleases&style=flat-square&color=246a4d&label=Download" alt="Download Release" /></a>
  <img src="https://img.shields.io/badge/Left%204%20Dead%202-Tauri%20v2%20%2B%20Rust-1b211e?style=flat-square&logo=rust&logoColor=8fd5b2" alt="Tauri v2 + Rust" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-4d6357?style=flat-square" alt="MIT License" /></a>
</p>

<p>
  <a href="https://github.com/FallenCrystal/Left4Addons/releases">下载便携版</a> ·
  <a href="#quickstart">源码构建</a> ·
  <a href="docs/guides/catalog-server-guide.md">部署 Catalog &amp; MCP</a> ·
  <a href="docs/README.md">架构文档</a>
</p>

<img src="preview/promo-hero.png" alt="Left4Addons — 为《求生之路 2》而生的现代模组管理器：多卷聚合、建图代码、深浅双色主题" width="100%" />

<br /><br />

<img src="preview/promo-organize.png" alt="多包自动聚合、启用预设实时 Diff 与四层正交组织模型" width="100%" />

<br /><br />

<img src="preview/promo-workshop-reconcile.png" alt="内置创意工坊免订阅下载、前置依赖补全与 Dummy Bypass 自愈对账" width="100%" />

<br /><br />

<img src="preview/promo-hotplug-filter.png" alt="-insecure 游戏内实时热插拔 Hotplug 与 Left4Filters 多模态内容安全过滤" width="100%" />

<br /><br />

<img src="preview/promo-catalog-mcp.png" alt="自托管 Catalog Server 目录服务与 OAuth 2.0 MCP AI 搜图" width="100%" />

</div>

---

<a id="quickstart"></a>
## 快速开始

### Windows 便携版

前往 [Releases](https://github.com/FallenCrystal/Left4Addons/releases) 下载 `left4addons-*-win-x64.zip`，解压后直接运行 `l4a-tauri.exe`（需已安装 Microsoft Edge WebView2 Runtime，运行数据默认便携保存在同级 `l4a/` 目录）。

### 从源码构建

需要 **Node.js 24** 与 **Rust Stable**（Windows 桌面端需 MSVC 工具链与 Windows SDK）：

```powershell
npm ci
cargo test --locked
npm run tauri:build:win-msvc
```

<details>
<summary>自托管 <code>l4a-server</code>（Catalog Server + MCP）与开发命令</summary>

```bash
# 构建管理控制台静态产物并启动目录服务（首次运行自动生成 catalog.toml 与管理员密码）
npm run catalog:build
cargo run -p l4a-server -- --config ./catalog.toml

# 前端校验与单测
npm run lint && npm run typecheck && npm test

# Linux 上交叉检查 Windows GNU 桌面薄壳
npm run build && cargo check --target x86_64-pc-windows-gnu -p l4a-tauri
```

完整部署与 MCP OAuth 接入步骤参见 [Catalog Server 部署指南](docs/guides/catalog-server-guide.md)。

</details>

<details>
<summary>文档与架构索引</summary>

- **总览**：[docs/README.md](docs/README.md) · [01. 总体架构与 Crate 分层](docs/architecture/01-overview.md) · [02. 领域模型与 SQLite](docs/architecture/02-domain-model.md)
- **核心机制**：[03. 多源工坊管道](docs/architecture/03-workshop-sources.md) · [04. Dummy Bypass 对账](docs/architecture/04-dummy-bypass-v2.md) · [05. 生命周期同步](docs/architecture/05-lifecycle-sync.md) · [06. 四层分组模型](docs/architecture/06-grouping-model.md) · [09. `-insecure` 热插拔 Hook](docs/architecture/09-insecure-game-hook-hotplug.md)
- **后端与指南**：[07. Catalog 后端设计](docs/architecture/07-catalog-backend.md) · [Catalog 部署与 MCP 指南](docs/guides/catalog-server-guide.md) · [REST API 规范](docs/api/catalog-server-api.md) · [镜像代理 (`mirrors.json`)](docs/guides/mirrors-configuration.md) · [Steamworks SDK 细节](docs/guides/steamworks-sdk-details.md) · [日志与审计](docs/guides/logging.md) · [08. 测试策略](docs/architecture/08-testing-strategy.md)

</details>

---

## 使用须知

- **Hotplug 边界**：仅支持 Windows 上带 `-insecure` 参数运行的最新未修改 L4D2 与 DXVK，绝不触碰受 VAC 保护的正常对局；热插拔瞬间窗口会短暂冻结数秒（不接受叠加 L4N、Skeeto 等第三方 Hook 时的崩溃反馈）。
- **Steamworks SDK 与 VAC**：启用本地 SDK 时启动游戏会导致短暂不被 VAC 信任（退出本软件后重启游戏即恢复）；推荐接入自托管 `l4a-server` 并在设置中关闭本地 SDK。
- **内容过滤依赖**：本地推理依赖 [Left4Filters](https://github.com/FallenCrystal/Left4Filters)（系统需预先具备 Git 与 Python 3 + venv），亦可直接切换至 Catalog 服务端或自定义端点。

基于 [MIT License](LICENSE) 开源。

<br />

---

<div align="center">
<sub>
月宝是阿卡琳姐姐的小宠物喵..（才不是）就是怎么了  <br />
月宝是阿卡琳的喵..小醋坛子怎么了喵..反正只能宠月宝喵（小孩子兼小宠物怎么了喵）
</sub>
</div>
