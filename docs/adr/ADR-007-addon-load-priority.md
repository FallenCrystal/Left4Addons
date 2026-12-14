# ADR-007: 组件加载优先级管理 (`addon_load_order` + `addonlist.txt` + Hotplug 实时重排)

- **状态**: 已采纳 (Accepted)
- **日期**: 2026-12-12
- **关联文档**: [02-domain-model.md](../architecture/02-domain-model.md), [06-grouping-model.md](../architecture/06-grouping-model.md), [09-insecure-game-hook-hotplug.md](../architecture/09-insecure-game-hook-hotplug.md), [ADR-006](./ADR-006-tree-folder-organization.md)

## 1. 背景

在求生之路 2（Source 引擎）中，当多个 `.vpk` 组件包含同名资源路径（例如多套武器皮肤、HUD 覆盖、音效补丁或地图修复包）时，引擎依据 `left4dead2/addonlist.txt` 中的条目顺序决定谁胜出：`engine.dll` 按列表**逆序**调用 `PATH_ADD_TO_HEAD (0)` 挂载，因此位于 `addonlist.txt` 顶部（索引 `0` / UI `#1`）的组件最终排在 `m_VPKFiles[0]`，拥有**最高加载优先级**，可覆盖排在后方的同名文件。

此前 Left4Addons 仅在 Hotplug 挂载时按 `addonlist.txt` 现有顺序保持稳定，缺乏用户可控的加载优先级编排能力。

## 2. 决策

### 2.1 存储模型：独立的 `addon_load_order` 表（SQLite 迁移 v4）
- 新增表 `addon_load_order (addon_id TEXT PRIMARY KEY, position INTEGER NOT NULL)` 与索引 `idx_addon_load_order_pos`，逻辑身份绑定至稳定的 `AddonId`（`ws:<id>` 或 `hash:<sha256>`）。
- 仅当表中存在记录时视为 `custom_order_active = true`；默认空表状态下 **100% 保持既有行为**，不打乱用户原有的 `addonlist.txt`。
- 当本地非工坊 `hash:` VPK 被原位修改并重新扫描时，`scanner` 在事务内迁移其 `addon_load_order` 记录，防止本地补丁包丢失优先级。
- 启停（`.vpk` ↔ `.vpk.disabled`）、重命名、在 `loading/` 与 `workshop/` 间移动、文件夹规则切换或应用启用预设均保留已保存的优先级位次。

### 2.2 `addonlist.txt` 同步与安全不变量
- 无论是否开启 `-insecure` Hotplug（即便 `enable_hotplug == false`），只要启用了自定义加载顺序：
  - 保存顺序 (`set_addon_load_order`)、启停/重命名/移动/安装组件 (`commit_vpk_hotplug`) 以及通过启动按钮启动游戏 (`launch_game`) 都会以原子方式同步 `left4dead2/addonlist.txt`。
- `AddonListFile::reorder_by_priority` 严格遵守安全不变量：
  1. 保留游戏内 Add-ons 菜单写入的 `"0"` / `"1"` 勾选状态（不强行覆盖未勾选项）；
  2. 保留非 `.vpk` 的解包目录条目与原始大小写、非 ASCII / CP_ACP 编码；
  3. 当自定义优先级激活时，将 Dummy Bypass v1/v2 占位 VPK 统一沉底至真实组件之后，避免占位包干扰真实资源优先级。
- 快照计算 `compute_load_priority_state` 检测外部程序或游戏对 `addonlist.txt` 的顺序修改（`addonlist_out_of_sync`）与游戏内取消勾选状态（`addonlist_disabled_addon_ids`），前端提供「重新应用已保存顺序」一键恢复。

### 2.3 `-insecure` Hotplug 实时重排（零协议升级）
- 复用既有 `HOOK_PROTOCOL_VERSION` 的 `ApplyHotplug` RPC（无需破坏 DLL 协议兼容性）：
  - 通过 $O(N)$ 且支持 NTFS Junction 路径别名展开的 `compute_reordered_vpks` 精确识别相对顺序发生**逆序（inversion）**的 VPK 子集；
  - 仅对发生逆序的 VPK 提取 `HotplugReloadHints` 并作为 `mount_vpks` 传入，连同新的 `desired_enabled_addon_vpks` 更新引擎头部挂载顺序，未发生相对变动的组件不会触发多余的材质/模型/音效重载；
  - 对局中（`in_game`）同样遵守选择性战役挂载与服务器 `RestrictAddons` / `sv_pure` 策略，受限变更自动延迟至返回主菜单同步；
  - 游戏运行中但未挂载 Hotplug 时，`set_addon_load_order` 仍会安全写入 `addonlist.txt` 并以 Toast 提示玩家重启游戏或连接 Hotplug 生效；若玩家随后连接 Hotplug，前端再弹出 Toast 询问是否立即重新加载组件。

### 2.4 交互体验与显式范围边界
- 在「分组」左侧快捷视图提供专属「加载优先级」面板（支持草稿批编辑 + 悬浮保存条、搜索过滤状态下亦可 Pointer Events 拖拽重排与右键「移到上方的组件上 / 移到下方的组件下」、勾选框切换显示已禁用组件、点击 `#排名` 精准跳转、快捷置顶/上下移/置底、按目录树顺序一键排列、多包整合原子折叠与拆分、内容过滤脱敏保护）；同时集成至组件库「按加载优先级排序」、目录/条目右键快捷置顶与组件详情面板快捷调节。
- **有意不做自动 VPK 冲突扫描**：依据 `docs/Q&A.md` 的设计共识，单纯基于文件名重合的自动冲突扫描误报率极高（例如 `addoninfo.txt` 或通用覆盖资源），因此本阶段专注提供清晰可控的优先级编排，不引入噪音式冲突告警。

## 3. 后果与影响

- **正面**：玩家在非 Hotplug 与 `-insecure` Hotplug 两种模式下均获得一致、可预测且不丢失的加载顺序控制；对未启用自定义顺序的用户零侵入。
- **权衡**：外部手工直接修改 `addonlist.txt` 不会自动覆写 SQLite 中的自定义顺序，而是通过 `addonlist_out_of_sync` 提示用户显式选择「重新应用已保存顺序」，避免静默丢失用户编排。
