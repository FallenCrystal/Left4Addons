<div align="center">
  <h1>Left4Addons</h1>
  <h3>另一个现代的 求生之路2 (L4D2) 模组管理器</h3>
  <sub>月宝是阿卡琳姐姐的小宠物喵.. (才不是) 就是怎么了  <br />
  月宝是阿卡琳的喵..小醋坛子怎么了喵..反正只能宠月宝喵 (小孩子兼小宠物怎么了喵)
  </sub>
  <img src="docs/preview/small_preview.png" alt="实机下最小窗口尺寸的截图, 启用 Hotplug 游玩广州增城 5.12 城中村 ">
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
  <a href="docs/guides/catalog-server-guide.md">部署 Catalog 搜索后端</a> ·
  <a href="docs/README.md">架构文档</a>
</p>
</div>

---

## Left4Addons是什么?

L4A (Left4Addons) 是另一个求生之路模组/组件管理器, 集成了 Steam 创意工坊.  
还集成了[敏感内容过滤器](https://github.com/FallenCrystal/Left4Filters), Hotplug 热加载/卸载模组等独特的功能.

> [!TIP]
> L4A (Left4Addons) 还处于开发早期. 可能包含错误. 欢迎贡献或打开问题! [AI 说明](#生成式-ai-声明)  
> 我们不会提供任何官方服务器. [为什么?](docs/Q&A.md#项目定位相关) [怎么部署 Catalog 服务?](docs/guides/catalog-server-guide.md)
> 
> 其它模组管理器如 [FireAxe](https://github.com/ktxiaok/FireAxe), [LytVPK](https://github.com/LaoYutang/lytvpk) 同样也很棒. 但是和 L4A 一起使用时, L4A 的部分功能开启可能会扰乱这些管理器的行为.  
> [不会推出公共/加速下载服务](docs/Q&A.md#为什么没有公共服务器), 或与组件无关的功能 (如安装DLL插件).   

<details>
<summary>查看由 Gemini 4 Neon 剪裁渲染的实机图片</summary>
<img src="docs/preview/promo-hero.png" alt="Left4Addons — 为《求生之路 2》而生的现代模组管理器：多卷聚合、建图代码、深浅双色主题" width="100%" />
<img src="docs/preview/promo-organize.png" alt="多包自动聚合、启用预设实时 Diff 与树状目录组织模型" width="100%" />
<img src="docs/preview/promo-workshop-reconcile.png" alt="内置创意工坊免订阅下载、前置依赖补全与 Dummy Bypass 自愈对账" width="100%" />
<img src="docs/preview/promo-hotplug-filter.png" alt="-insecure 游戏内实时热插拔 Hotplug 与 Left4Filters 多模态内容安全过滤" width="100%" />
<img src="docs/preview/promo-catalog-mcp.png" alt="自托管 Catalog Server 目录服务与 MCP AI 搜图" width="100%" />
</details>

### 功能列表:
- 基本的开关模组, 查看组件内容, 地图代码识别. 自动识别游戏安装路径等.
- 直接使用 [Steam 创意工坊](https://steamcommunity.com/app/550/workshop/). 提供内置搜索, Tag, 合集, 下载等. 内置画廊和组件详情
- 下载创意工坊组件时处理组件的依赖项.
- 自动检测从创意工坊上下架的物品
- Dummy Bypass : 将创意工坊的组件移出 `workshop` 而无需取消订阅. [了解更多](docs/Q&A.md#dummy-bypass)
- Hotplug: 动态加载模组. [了解更多](docs/Q&A.md#hotplug-相关)
- 分组: 树状/文件夹嵌套, 单选规则以及一键切换 Playlist 等. [了解更多](docs/architecture/06-grouping-model.md)

<details>
<summary>还有一些无关紧要的东西...</summary>

- 内容过滤器: 基于 [Left4Filters 小模型](https://github.com/FallenCrystal/Left4Filters) 的内容过滤器. [为什么会有这个?](docs/Q&A.md#为什么会有-left4filters) / [部署](docs/guides/local-filter-setup.md)
- 直接在启动器内启动游戏 (也可以顺带自动注入 Hotplug)
- 自动对多Part地图进行整合分包 (默认开启). [不能保证分类所有战役Part.](docs/Q&A.md#未能自动合并战役-即使热门的战役也是如此)
- 使用[Catalog上的MCP](docs/guides/catalog-server-guide.md#catalog-mcp可选)改善AI的搜索结果.  
让它给你推荐地图, 整理模组, 或是代替从b站视频里提取组件之类的..
</details>

不需要安装器, 直接将exe和l4a文件夹解压在空白文件夹就可以使用了.  
如果网络不佳无法访问 Steam, 请使用或部署一个 Catalog 服务器, 并使用加速器或代理软件.

Dummy Bypass 和 Hotplug 默认关闭, 因为这些功能是实验性的或可能干扰游戏或其它模组管理器的行为.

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

完整部署与 MCP 接入步骤参见 [Catalog Server 部署指南](docs/guides/catalog-server-guide.md)。

</details>

<details>
<summary>文档与架构索引</summary>

- **总览**：[docs/README.md](docs/README.md) · [01. 总体架构与 Crate 分层](docs/architecture/01-overview.md) · [02. 领域模型与 SQLite](docs/architecture/02-domain-model.md)
- **核心机制**：[03. 多源工坊管道](docs/architecture/03-workshop-sources.md) · [04. Dummy Bypass 对账](docs/architecture/04-dummy-bypass-v2.md) · [05. 生命周期同步](docs/architecture/05-lifecycle-sync.md) · [06. 树状目录组织模型](docs/architecture/06-grouping-model.md) · [09. `-insecure` 热插拔 Hook](docs/architecture/09-insecure-game-hook-hotplug.md)
- **后端与指南**：[07. Catalog 后端设计](docs/architecture/07-catalog-backend.md) · [Catalog 部署与 MCP 指南](docs/guides/catalog-server-guide.md) · [REST API 规范](docs/api/catalog-server-api.md) · [镜像代理 (`mirrors.json`)](docs/guides/mirrors-configuration.md) · [Steamworks SDK 细节](docs/guides/steamworks-sdk-details.md) · [本地内容过滤器配置](docs/guides/local-filter-setup.md) · [日志与审计](docs/guides/logging.md) · [08. 测试策略](docs/architecture/08-testing-strategy.md)

</details>

---

## 生成式 AI 声明

该项目使用了 AI 生成代码, 文档等内容. 以下是该项目使用过的模型:
- GPT 6.2 Sol: Catalog后端代码审查/修改. [Left4Filters](https://github.com/FallenCrystal/Left4Filters) 集成审查. PR 审查和决定 PR 是否合并.
- Gemini 4 Carbon: 前后端代码编写和审查.
- Gemini 4 Neon: 前端代码编写. [Left4Filters](https://github.com/FallenCrystal/Left4Filters) 训练和集成.
- Claude Opus 5.5: 日志模块编写. PR 审查和决定 PR 是否合并.
- Claude Sonnet 5.5: 清理代码. 通常负责带有 `clean` label 的分支
- Gemini 4 Hydrogen: 清理代码. 通常负责带有 `clean` label 的分支

有关 [v1 版本](https://github.com/FallenCrystal/Left4Addons/tree/v1) 所使用的模型, 请前往该分支的 README 查看.

我们接受 AI 贡献. 但是:
- 需要打开PR或贡献: 请写明目标 (可以不包含原始提示词), 工具和模型型号. 
- 需要打开Issue: 禁止生成或标记代码相关片段. 尽可能描述用户所描述的指定问题. 提供更多的日志或其它可用信息.

[我对AI的看法](docs/Q&A.md#ai-相关)

---

## 使用须知

- **Hotplug 边界**：仅支持 Windows 上带 `-insecure` 参数运行的最新未修改 L4D2 与 DXVK，绝不触碰受 VAC 保护的正常对局；热插拔瞬间窗口会短暂冻结数秒（不接受叠加 L4N、Skeeto 等第三方 Hook 时的崩溃反馈）。
- **Steamworks SDK 与 VAC**：启用本地 SDK 时启动游戏会导致短暂不被 VAC 信任（退出本软件后重启游戏即恢复）；推荐接入自托管 `l4a-server` 并在设置中关闭本地 SDK。
- **内容过滤依赖**：本地命令行推理依赖用户独立部署的 [Left4Filters](https://github.com/FallenCrystal/Left4Filters)（`--stdio` 模式，详见[配置指南](docs/guides/local-filter-setup.md)）。

基于 [MIT License](LICENSE) 开源。

<br />
