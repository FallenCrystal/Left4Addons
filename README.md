<div align="center">
<h1>Left4Addons</h1>
<h3>另一个现代的 求生之路2 (L4D2) 模组管理器</h3>
<sub>月宝是阿卡琳姐姐的小宠物喵.. (才不是) 就是怎么了  <br />
月宝是阿卡琳的喵..小醋坛子怎么了喵..反正只能宠月宝喵 (小孩子兼小宠物怎么了喵)
</sub>
</div>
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
</div>

---

## Left4Addons是什么?

L4A (Left4Addons) 是另一个求生之路模组/组件管理器, 集成了 Steam 创意工坊.  
还集成了[敏感内容过滤器](https://github.com/FallenCrystal/Left4Filters), Hotplug 热加载/卸载模组等独特的功能.

> [!TIP]
> L4A (Left4Addons) 还处于开发早期. 可能包含错误. 欢迎贡献或打开问题! [AI 说明](#生成式-ai-声明)  
> 我们不会提供任何官方服务器 (未来可能会提供第三方公共服务器列表).  
> 您可以自己[部署 Catalog 服务](docs/guides/catalog-server-guide.md). 不需要 Steam API Key, 只需一个可选的 Steam 小号即可.
> 
> 其它模组管理器如 [FireAxe](https://github.com/ktxiaok/FireAxe), [LytVPK](https://github.com/LaoYutang/lytvpk) 同样也很棒. 是否能和 L4A 共存需要测试.  
> L4A 专注于求生之路游戏本身的 `.vpk` 模组, [Steam 创意工坊](https://steamcommunity.com/app/550/workshop/).  
> 不会推出公共/加速下载服务, 或与组件无关的功能 (如安装DLL插件).  
> 要使用代理, 特定CDN或将创意工坊请求路由到其它 HTTP API, 请配置 [mirrors.json](docs/guides/mirrors-configuration.md)

> [!IMPORTANT]
> 截至目前, L4A 不支持模组优先级选项, 且分组模型还非常简陋. 如果您恰好需要这些功能, 请打开一个问题, 之后再回来看看!

<details>
<summary>查看由 Gemini 4 Neon 剪裁渲染的实机图片</summary>
<img src="preview/promo-hero.png" alt="Left4Addons — 为《求生之路 2》而生的现代模组管理器：多卷聚合、建图代码、深浅双色主题" width="100%" />
<img src="preview/promo-organize.png" alt="多包自动聚合、启用预设实时 Diff 与四层正交组织模型" width="100%" />
<img src="preview/promo-workshop-reconcile.png" alt="内置创意工坊免订阅下载、前置依赖补全与 Dummy Bypass 自愈对账" width="100%" />
<img src="preview/promo-hotplug-filter.png" alt="-insecure 游戏内实时热插拔 Hotplug 与 Left4Filters 多模态内容安全过滤" width="100%" />
<img src="preview/promo-catalog-mcp.png" alt="自托管 Catalog Server 目录服务与 OAuth 2.0 MCP AI 搜图" width="100%" />
</details>

### 功能列表:
- 基本的开关模组, 查看组件内容, 地图代码识别. 自动识别游戏安装路径等.
- 直接使用 [Steam 创意工坊](https://steamcommunity.com/app/550/workshop/). 提供内置搜索, Tag, 合集, 下载等. 内置画廊和组件详情
- 下载创意工坊组件时处理组件的依赖项.
- 自动检测从创意工坊上下架的物品
- Dummy Bypass : 保留创意工坊订阅的情况下, 生成假文件 (Dummy) 来阻止游戏下载同版本的模组. 不再需要取消订阅.
- Hotplug: 动态加载模组. 模型可以直接在游戏内生效 (无需重进服务器), 地图 / VScript 则需要在主菜单热加载才会起作用.
- 内容过滤器: 基于 [Left4Filters 小模型](https://github.com/FallenCrystal/Left4Filters) 的不合适宜的内容过滤器.
- 直接在启动器内启动游戏 (也可以顺带自动注入 Hotplug)
- 自动对多Part地图进行分组 (但是由于缺少标准 部分战役不会自动合并 请自行合并)

不需要安装器, 直接将exe和l4a文件夹解压在空白文件夹就可以使用了.  
如果网络不佳无法访问 Steam, 请使用或部署一个 Catalog 服务器, 并使用加速器或代理软件.

内容过滤器需在本地独立配置 [Left4Filters](https://github.com/FallenCrystal/Left4Filters) Python 环境，并在设置中填写 `--stdio` 启动命令（或接入自定义 HTTP 过滤端点）。  
完整安装步骤与命令示例参见 [本地内容过滤器配置指南](docs/guides/local-filter-setup.md)。

Dummy Bypass 和 Hotplug 默认关闭, 因为这些功能是实验性的或可能干扰游戏或其它模组管理器的行为.  
仅在您确认想要使用 L4A 并且您知道它会做什么的情况下在设置内开启.

Hotplug 支持 DXVK, 兼容 L4N 和其它一些 Hook. 但Hook行为本身具有风险, 可能会破坏内存, 崩溃游戏, 随着游戏更新出现 Bug.  
(但V社应该不会再更新引擎方面的内容了 还是Outbreak更的概率大一点)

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
- **后端与指南**：[07. Catalog 后端设计](docs/architecture/07-catalog-backend.md) · [Catalog 部署与 MCP 指南](docs/guides/catalog-server-guide.md) · [REST API 规范](docs/api/catalog-server-api.md) · [镜像代理 (`mirrors.json`)](docs/guides/mirrors-configuration.md) · [Steamworks SDK 细节](docs/guides/steamworks-sdk-details.md) · [本地内容过滤器配置](docs/guides/local-filter-setup.md) · [日志与审计](docs/guides/logging.md) · [08. 测试策略](docs/architecture/08-testing-strategy.md)

</details>

---

## 生成式 AI 声明

该项目使用了 AI 生成代码, 文档等内容. 以下是该项目使用过的模型:
- GPT 6.2 Sol: Catalog后端代码审查/修改. [Left4Filters](https://github.com/FallenCrystal/Left4Filters) 集成审查. PR 审查和决定 PR 是否合并.
- Gemini 4 Carbon: 前后端代码编写和审查.
- Gemini 4 Neon: 前端代码编写. [Left4Filters](https://github.com/FallenCrystal/Left4Filters) 训练和集成.
- Claude Opus 5.5: 日志模块编写. PR 审查和决定 PR 是否合并.

有关 [v1 版本](https://github.com/FallenCrystal/Left4Addons/tree/v1) 所使用的模型, 请前往该分支的 README 查看.

我们接受 AI 贡献. 但是:
- 需要打开PR或贡献: 请写明目标 (可以不包含原始提示词), 工具和模型型号. 
- 需要打开Issue: 禁止生成或标记代码相关片段. 尽可能描述用户所描述的指定问题. 提供更多的日志或其它可用信息.

---

## 使用须知

- **Hotplug 边界**：仅支持 Windows 上带 `-insecure` 参数运行的最新未修改 L4D2 与 DXVK，绝不触碰受 VAC 保护的正常对局；热插拔瞬间窗口会短暂冻结数秒（不接受叠加 L4N、Skeeto 等第三方 Hook 时的崩溃反馈）。
- **Steamworks SDK 与 VAC**：启用本地 SDK 时启动游戏会导致短暂不被 VAC 信任（退出本软件后重启游戏即恢复）；推荐接入自托管 `l4a-server` 并在设置中关闭本地 SDK。
- **内容过滤依赖**：本地命令行推理依赖用户独立部署的 [Left4Filters](https://github.com/FallenCrystal/Left4Filters)（`--stdio` 模式，详见[配置指南](docs/guides/local-filter-setup.md)），亦可切换至自定义 HTTP 推理端点。

基于 [MIT License](LICENSE) 开源。

<br />
