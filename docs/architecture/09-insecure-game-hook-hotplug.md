# 09. `-insecure` 游戏实例组件管理 Hook 与动态热插拔架构

## 1. 背景：为何外部文件改名与 `addonlist.txt` 无法在运行期热插拔

对《求生之路 2》（32 位进程 `left4dead2.exe`）二进制模块的反汇编验证揭示了两个底层限制：

1. **`CPackedStore` 独占句柄缓存锁死物理 `.vpk` 文件（`filesystem_stdio.dll`）**：
   - L4D2 将所有 `.vpk`（含官方分卷与 `addons/` 下的第三方模组包）挂载于 `CBaseFileSystem::m_VPKFiles`（`CFileSystem_Stdio + 0x1CC`）。
   - 引擎启动执行 `FileSystem_UpdateAddonPaths` 读取 `addoninfo.txt` / `missions/*.txt` 时，`CPackedStore::GetDataFileHandle`（`filesystem_stdio.dll+0x2D7B0`）调用 `CreateFileA(..., GENERIC_READ, FILE_SHARE_READ /* 0x1 */, ...)` 打开每个已启用 `.vpk`，**未携带 `FILE_SHARE_DELETE` (`0x4`)**，且该 Win32 `HANDLE` 常驻于 512 槽内联缓存直至 `CPackedStore::~CPackedStore()` 析构。
   - 因此，游戏运行期间外部管理器对已启用 `.vpk` 执行重命名（`.vpk` -> `.vpk.disabled`、批量改名、目录迁移）或覆盖/删除时，Windows NT 直接返回 `ERROR_SHARING_VIOLATION`（OS error 32）。
2. **对局内 `update_addon_paths` 静默失效（`engine.dll`）**：
   - 控制台命令 `update_addon_paths`（`engine.dll+0x17D850`）与 `unload_all_addons`（`+0x17D870`）在入口处检查客户端状态 `cl.m_nSignonState < 2`（`SIGNONSTATE_CONNECTED`）。
   - 一旦玩家处于任意本地单机地图或服务器对局中（`m_nSignonState >= 2`），上述命令直接 `ret` 沦为空操作；且后续章节切换或退回主菜单触发 `ShouldLoadAddons`（`+0x17B770`）时，引擎仍按旧版 `g_AddonInfo` 列表重排挂载顺序。

---

## 2. 双重 `-insecure` 硬性安全门禁（VAC 安全边界）

Left4Addons **绝不**向未携带 `-insecure` 启动参数的正版受保护实例注入任何代码或申请写内存权限：

1. **宿主侧门禁（64 位 `l4a-core::game::win32`）**：
   - 通过 `NtQueryInformationProcess(ProcessWow64Information = 26)` 读取目标 32 位进程的 `PEB32` -> `RTL_USER_PROCESS_PARAMETERS32 + 0x40` 命令行，使用 `l4a_protocol::has_insecure_launch_flag` 按引号与空白词法边界精确匹配独立的 `-insecure` 标志。
   - 若缺失 `-insecure`，状态机立即标记为 `RunningSecured`，绝不调用 `OpenProcess(PROCESS_VM_WRITE | PROCESS_CREATE_THREAD)`，并在 UI 顶栏与设置页给出琥珀色受保护提示。
2. **进程内自检门禁（32 位 `l4a-game-hook` DLL）**：
   - 工作线程启动首行即检查进程内 `GetCommandLineW()` 是否含独立 `-insecure` 参数；若不满足，立即置位 `Local\L4AGameHookFailed_<pid>` 并执行 `FreeLibraryAndExitThread(hModule, 0)`，不触碰任何引擎接口或窗口钩子。

---

## 3. 跨位宽架构与无冲突主线程派发

```mermaid
sequenceDiagram
    participant UI as React UI / Tauri (x64)
    participant Core as L4aEngine + GameInstanceManager (x64)
    participant Pipe as Named Pipe Left4AddonsHook_<pid>
    participant Hook as l4a-game-hook.dll (x86 in left4dead2.exe)
    participant FS as VFileSystem018 / VEngineClient013

    UI->>Core: toggle_addons / apply_profile / move / rename / delete / update
    Core->>Pipe: 1. UnmountVpks([target.vpk])
    Pipe->>Hook: PostMessage(Valve001, WM_NULL) -> PollInputState (帧边界主线程)
    Hook->>FS: AsyncFinishAll -> RemoveVPKFile(path) -> ~CPackedStore() -> CloseHandle()
    Hook-->>Core: Unmounted (句柄锁已释放)
    Core->>Core: 2. FileChanges::run (原子重命名/替换/Dummy v2 + SQLite 提交，过滤 Dummy 占位包)
    Core->>Pipe: 3. ApplyHotplug(unmount, mount_real_vpks, desired_enabled, ReloadHints)
    Pipe->>Hook: 帧边界主线程执行
    alt 主菜单 (m_nSignonState < 2)
        Hook->>FS: ExecuteClientCmd[103]("update_addon_paths; mission_reload[; cc_reload]") (同步执行)
    else 对局内 (m_nSignonState >= 2)
        Hook->>FS: AsyncSuspend[45] + MaterialSystem->Lock() + ReorderOrAddVPKFile(小写目录前缀, PATH_ADD_TO_HEAD = 0)
        Hook->>FS: UncacheAllMaterials -> r_flushlod -> Client OnNewModel + Server BoneCache/BoneFollower 刷新 -> CacheUsedMaterials
        Hook->>FS: MaterialSystem->Unlock() -> ReloadTextures() -> AsyncResume[46]
        Hook->>FS: 音效(snd_async_flush)/字幕/Rosetta 刷新 (规避对局内 hud_reloadscheme 与粒子定义清空)
    end
    Hook-->>Core: HotplugApplied (HotplugSyncReport)
    Core-->>UI: CoreEvent::AddonHotplugApplied & GameInstanceStatusChanged
```

### 关键工程设计点
- **64 位宿主 -> 32 位目标安全注入**：`l4a-core::game::pe_exports` 直接解析目标进程内 32 位 `kernel32.dll` 的 `IMAGE_EXPORT_DIRECTORY`（含 `SizeOfImage` 边界检查与转发导出过滤）获取 32 位 `LoadLibraryW` 地址，配合三态模块枚举（仅在 `ModulePresence::Absent` 时注入，杜绝模块引用计数累加）。
- **纯净帧边界主线程钩子（与 `L4Tweak` 等工具零冲突共存）**：不使用运行在 `ntdll!KiUserCallbackDispatcher` 内核回调栈内的 `WH_GETMESSAGE`（避免 `0xC000041D` 包装异常），也不覆盖 `GWLP_WNDPROC` 或 `ISurface::RunFrame`，而是替换 `InputSystemVersion001` 槽位 9（`IInputSystem::PollInputState`，位于 `CEngine::Frame` 之前的主循环帧边界；零售 `inputsystem.dll` 会在 `PollInputState` 内部泵 `PeekMessageA`/`TranslateMessage`/`DispatchMessageA`，因此钩子通过汇编尾部跳转先排空在途计数再执行原函数，防止模式菜单消息重入导致误判脱钩）。
- **`PATH_ADD_TO_HEAD (0)` 优先级、`addon_load_order` / `addonlist.txt` 顺序保持与模型/材质校验和原子刷新**：
  - 自定义 `.vpk` 一律按有效优先级顺序（启用自定义优先级时以 SQLite `addon_load_order` 为单一事实来源并同步写回 `addonlist.txt`，未启用时沿用 `addonlist.txt` 现有顺序；第 0 项位于 `m_VPKFiles[0]` 优先级最高，严格对齐 `engine.dll` `+0x17B680` -> `FileSystem_UpdateAddonPaths` `+0x17D711` -> `ShouldLoadAddons` `+0x17B8B0` 的逆序头插链，详见 [ADR-007](../adr/ADR-007-addon-load-priority.md)）以 `PATH_ADD_TO_HEAD = 0` 头插于 `m_VPKFiles` 头部（优先于 `update\pak01_dir.vpk` .. `left4dead2\pak01_dir.vpk`），且宿主严格过滤掉 `DummyV1`/`DummyV2` 占位包不予挂载。
  - 对局中热插拔模型或材质包时，严格对齐引擎底层锁序：在 `VFileSystem018` `AsyncSuspend`（槽位 `45`）保护下先加 `MaterialSystem->Lock()` 暂停 DX9/Vulkan (DXVK) 渲染队列，执行 `UncacheAllMaterials()` -> 同步调用 `r_flushlod`（`CModelLoader::Studio_ReloadModels(true)` 清空客户端/服务端实体 `CStudioHdr` 并以 `0x7FFFFF7B` 同时驱逐 `MDLCACHE_STUDIOHDR` 与 `MDLCACHE_STUDIOHWDATA`，杜绝 `GetHardwareData failed` 校验和崩溃；注：**严禁**对局内全局传入 `MDLCACHE_FLUSH_VCOLLIDE = 0x04`，否则 `datacache.dll` 会释放活动刚体与地图道具仍持有的 `IVP_Compact_Surface` 指针引发 UAF）-> 遍历 `VClientEntityList003` 全部活动 `C_BaseAnimating` 调用 `OnNewModel()`（按新模型的 `numbones` 扩容 `m_CachedBoneData`、`m_Attachments` 与摇晃骨骼，防止骨骼数增加的替换模型在 `SetupBones` 中越界踩坏 `tier0` 堆头）-> 在单机/本地建主对局中通过 `ServerGameDLL005` 槽位 34（`InvalidateMdlCache`）与 MSVC RTTI 零硬编码内省遍历 `server.dll` 的 `gEntList`，对全部服务端 `CBaseAnimating` 显式调用 `Studio_DestroyBoneCache(m_boneCacheHandle)` 清零旧模型遗留的 `CBoneCache` 映射表，并在遍历结束后对拥有物理骨骼跟随体的 `CDynamicProp` 调用 `DestroyBoneFollowers` + `CreateBoneFollowers` 按新 `CStudioHdr` 重新解析骨骼名索引（消除双模组骨骼数/顺序切换时读取未初始化栈矩阵向 `vphysics.dll` 注入 `NaN` 导致的 `p_minimize_PF` 空指针崩溃）-> `CacheUsedMaterials()`（注：`CHLClient::vslot[87]` 重建全局粒子清单仅在主菜单 `!IsConnected()` 下调用，避免对局内销毁活动地图专属粒子 `m_pDef`）；随后**先释放 `MaterialSystem->Unlock()` 再执行 `ReloadTextures()`**（避免 `ForceSingleThreaded()` 在持锁期间将 `m_ThreadMode` 置 0 导致多核渲染 `mat_queue_mode 2` 锁计数失衡），最后调用 `AsyncResume`（槽位 `46`）。
- **对局内安全防崩与跨章节状态保持**：
  - 对局内严格禁用 `hud_reloadscheme`（L4D2 `client.dll+0x2C1B20` 的 `CStatsCrawl::ApplySchemeSettings` 在对局内因 `m_iTotalHeight == 0` 必现 `0xC0000094` 整数除零并被 Steam Breakpad 静默转储退出），音频刷新采用引擎原生 `snd_async_flush`（`CAsyncWavDataCache::Flush(0)`）替代会销毁重建 `mss32.dll` `MSSAsync` 线程并抛出 `0x406D1388` 线程命名异常的 `snd_restart`；HUD 贴图（`.vtf`）仍由 `ReloadTextures()` 实时热替换，`.res` 布局文件则在退回主菜单时自动补刷 `hud_reloadscheme`。
  - 对局中禁止卸载当前正在游玩的 `.bsp` 地图所属模组（`AddonSummary.maps` 命中 `GetLevelNameShort()` 时提前拦截提示）。
  - **战役/模式按需作用域隔离（严格对齐 `engine.dll!FileSystem_UpdateAddonPaths` 与 `ShouldLoadAddons` 专服/单机双分支）**：L4D2 原生在连接远程专用服务器（`!sv.IsActive()`）时会将非当前战役的 `eAddonType == 1`（含 `missions/*.txt`，以及与战役包共享同一 `addoninfo.txt` CRC32 的多卷附属材质/模型包）与非当前模式的 `eAddonType == 2`（含 `modes/*.txt`）从 `m_VPKFiles` 卸载；而在单机/本地建主（`sv.IsActive() != 0`，`engine.dll+0x17B906..+0x17B941`）时则调用 `ReorderOrAddVPKFile(vpk, 1 /* PATH_ADD_TO_TAIL */)` 将非当前战役/模式包排到全部官方 `pak01_dir.vpk` **之后**（保留 `missions/*.txt` 可供投票/换图枚举，但同名武器/物品模型与材质被前方的官方 `pak01_dir.vpk` 遮蔽而不生效）。Left4Addons 通过 `l4a_protocol::head_mounted_vpks` 精确切分首个官方 `pak01_dir.vpk` 之前的头部生效段与队尾休眠段，在宿主侧（`l4a_vpk::plan_in_game_vpk_mounts_with_policy`）与进程内状态机（`HookStateMachine::build_in_game_head_order`）双重实施作用域过滤：对局内热插拔与章节切换仅挂载/重排全局通用模组（`eAddonType == 0`）与当前对局已在头部挂载/匹配的战役包，绝不将队尾休眠战役包提权至 `pak01_dir.vpk` 之前。
  - **服务器 `addonconfig.cfg` (`RestrictAddons`) 与 `sv_pure` 策略遵循（零硬编码 RVA 实时内省）**：
    - L4D2 服务器通过两套独立机制限制客户端第三方组件：① `cfg/addonconfig.cfg` 的 `RestrictAddons` 段（默认 `versus` 对抗、`scavenge` 清道夫、`mutation12` 写实对抗、`mutation15` 对抗生存为 `1`，或由服务端插件覆写）在 `CGameServer::FillServerInfo`（`engine.dll+0x133CD0`）写入 `SVC_ServerInfo::m_bIsVanilla`（`+0x5D`），客户端收到后触发 `CEngineClient::ShouldLoadAddons(bRestrictAddons = true)`（`VEngineClient013` 槽位 179），卸载全部全局替换组件（`eAddonType == 0`），仅在游玩第三方战役地图时保留该战役包及其同 CRC 附属分包（官方 `c1m1`..`c14m2` 地图则全部卸载）；② `sv_pure 1`/`2`（注：引擎内 `sv_pure` 为 `ConCommand` 而非 `ConVar`）通过 `SVC_VoiceInit`/`CPureServerWhitelist` 下发白名单并挂载于 `CClientState::m_pPureServerWhitelist`（`[cl + 0x3207C]`，`CPureServerWhitelist::IsInFullyPureMode` 位于 `[wl + 0x88]`），强行头插自定义 VPK 会覆盖官方资产并在 `CLC_FileCRCCheck`（`engine.dll+0x92E00`）中被服务器踢出。
    - `l4a-game-hook` 纯粹通过接口虚表与指令特征动态推导上述状态（`VEngineClient013` 槽位 26/27 提取 `GetBaseLocalClient` + `FindCommand("sv_pure")` 提取 `m_pPureServerWhitelist` 与 `IsInFullyPureMode` 偏移 + `VFileSystem018` 槽位 92 提取 `m_pWhiteList` 兜底；`VEngineClient013` 槽位 74 `GetNetChannelInfo` -> `CNetChan` 槽位 29 `RegisterMessage` 提取 `m_NetMessages` 向量 -> 定位 `SVC_ServerInfo` 读取 `m_bIsVanilla` 与 `m_szModeName`），避免硬编码 `.data` RVA，并真实遵循服务端 `addonconfig.cfg` 开关（若服务器配置 `"versus" "0"` 且 `sv_pure 0`，对抗模式依然允许热重载）。
    - 当对局内检测到 `server_vanilla_mode` 或 `sv_pure >= 1` 时：`L4aEngine` 与 `HookStateMachine` 均只执行磁盘操作与已禁用 VPK 卸载，拒绝向受限对局头插未挂载的第三方替换包（无实际挂载变更时不触发 `r_flushlod`/`ReloadTextures` 卡顿），若玩家从合作模式直接切入受限对抗/`sv_pure` 服务器则自动驱逐会话内残留的第三方包，并在退回主菜单或切回无限制合作服时自动恢复同步。
  - 对局内热插拔后置位 `dirty_in_game`：章节切换触发 `ShouldLoadAddons` 后仅补卸载会话内已禁用包（`session_unmounted_vpks`）并按优先级补挂载会话内新增包（`session_mounted_vpks`）；退回主菜单（`IsConnected()` 由 `true` 变 `false`）时同步执行 `ExecuteClientCmd("update_addon_paths; mission_reload; cc_reload")` 与主菜单全量重同步收敛（严格避免对局内及无条件执行 `hud_reloadscheme`）。
