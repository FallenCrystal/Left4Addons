# 本地内容过滤器配置指南 (`Left4Filters --stdio`)

Left4Addons 的敏感内容过滤功能支持两种模式：

1. **本地命令行推理（推荐）**：由你在独立 Python 环境中安装 [Left4Filters](https://github.com/FallenCrystal/Left4Filters)，然后在 Left4Addons 内填入其 `--stdio` 启动命令。Left4Addons 直接通过子进程 `stdin`/`stdout` JSONL 通信，**不再在客户端目录中执行 `git clone`、创建虚拟环境或开放本地 HTTP 端口**。
2. **自定义 HTTP 端点**：指向你自己部署的远程或局域网 HTTP 过滤服务（`POST /predict`）。

完整的模型依赖与加速后端说明也可参阅上游 [Left4Filters `deploy/README.md`](https://github.com/FallenCrystal/Left4Filters/blob/main/deploy/README.md)。

---

## 1. 准备 Left4Filters 运行环境

### Windows (PowerShell)

```powershell
# 1. 获取 Left4Filters 源码（也可直接从 GitHub 下载 ZIP 解压）
git clone https://github.com/FallenCrystal/Left4Filters.git
cd Left4Filters

# 2. 创建独立虚拟环境并安装依赖
py -3 -m venv .venv
.\.venv\Scripts\python.exe -m pip install --upgrade pip
.\.venv\Scripts\python.exe -m pip install -r deploy\requirements.txt
```

### Linux / macOS

```bash
git clone https://github.com/FallenCrystal/Left4Filters.git
cd Left4Filters

python3 -m venv .venv
./.venv/bin/python -m pip install --upgrade pip
./.venv/bin/python -m pip install -r deploy/requirements.txt
```

> [!TIP]
> 如需使用 **CUDA** 或实验性 **WebGPU** 加速预览图编码，请按 [Left4Filters `deploy/README.md`](https://github.com/FallenCrystal/Left4Filters/blob/main/deploy/README.md) 安装对应运行时，并在启动命令中追加 `--vision-provider cuda` 或 `--vision-provider webgpu`。

---

## 2. 在 Left4Addons 中配置启动命令

打开 Left4Addons → **设置 → 内容过滤**：

1. 将 **推理过滤源** 保持为 **本地推理服务**。
2. 在 **启动命令 (stdio)** 中填入绝对路径命令（含空格的路径请用双引号包裹）：
   - **Windows 示例**：
     ```text
     "C:\Tools\Left4Filters\.venv\Scripts\python.exe" "C:\Tools\Left4Filters\deploy\l4filter.py" --stdio
     ```
   - **Linux / macOS 示例**：
     ```text
     /opt/Left4Filters/.venv/bin/python /opt/Left4Filters/deploy/l4filter.py --stdio
     ```
   - **可选参数**：
     - `--threads <N>`：指定 CPU 推理线程数（例如 `--threads 4`）
     - `--vision-provider cpu|cuda|webgpu`：指定图像编码后端
     - `--vision-cache-size <N>`：进程内图像特征缓存容量（`--stdio` 默认 `256`）
     - `--model-dir <PATH>`：手动指定模型权重目录
3. **工作目录 (可选)**：如果上面的命令全为绝对路径，留空即可；若使用相对路径（例如 `..\.venv\Scripts\python.exe l4filter.py --stdio`），可将工作目录填为 `Left4Filters/deploy`。
4. 点击 **测试连通性 (Ping)**：客户端会拉起一次探针进程校验握手与 `health` 响应，成功后显示模型名称、版本与当前推理后端。
5. 开启 **启用敏感内容过滤** 并按 `Ctrl+S` 保存配置。若已开启 **需要评估时自动启动本地推理进程**，浏览创意工坊或本地组件库时会自动按需拉起常驻进程并在退出时优雅关闭。

> [!NOTE]
> **无 Shell 解析规则**：Left4Addons 直接将启动命令拆分为 `(可执行文件, 参数数组)` 启动，**不会**调用 `cmd.exe` 或 `/bin/sh`（因此不支持 `&&`、`|`、环境变量展开或批处理重定向）。未加引号的 Windows 路径反斜杠（如 `C:\Tools\python.exe`）会被原样保留；若路径包含空格或单引号 `'`，请用双引号 `"..."` 包裹。

---

## 3. 从旧版内置自动部署迁移

升级到当前版本后，旧配置文件（`settings.toml`）中遗留的内置自动部署字段（`repoUrl`、`localParams`、`trackLatest`、`pinnedCommit` 等）会被自动忽略（原有的 `localParams.maxImages` 会自动迁移至顶层 `maxImages`）；如果此前启用了本地自动部署且尚未填写 `localCommand`，客户端会在加载配置时自动将 `filter.enabled` 暂停为 `false`，避免反复报错。

按上面第 1–2 步填好 **启动命令 (stdio)** 并重新打开总开关后即可恢复过滤。原内置下载的 `l4a/filters/` 目录（如有）不再使用，可按需手动删除以释放磁盘空间。

---

## 4. 使用自定义 HTTP 端点（可选）

如果希望在另一台机器或 Docker 容器中运行过滤服务：

```bash
# 在服务端以 HTTP 模式启动 Left4Filters
python deploy/server.py --host 127.0.0.1 --port 18790
```

然后在 Left4Addons → **设置 → 内容过滤** 将推理源切换为 **自定义端点**，填入 `http://127.0.0.1:18790/predict`（非本机地址若开启了“仅允许 HTTPS”，需通过 HTTPS 反向代理暴露）。

---

## 5. 自定义本地 stdio 过滤器协议参考

任何遵循以下 UTF-8 JSONL（每行一条 JSON）协议的可执行程序均可直接接入 Left4Addons 的本地命令行推理模式：

- **启动就绪事件（Worker → Client，`stdout`）**：
  ```json
  {"event":"ready","model":"Left4FiltersModel","version":"1.1.0","vision_provider":"CPUExecutionProvider"}
  ```
  > 所有调试日志与第三方库输出必须重定向到 `stderr`（Left4Addons 会将其转发至 `l4a::filter_worker` 日志）；`stdout` 仅用于输出协议 JSON 行。
- **健康检查 (`health`)**：
  - 请求：`{"id":1,"op":"health"}`
  - 响应：`{"id":1,"status":"ok","model":"...","version":"...","vision_provider":"..."}`
- **推理请求 (`predict`)**：
  - 请求：`{"id":2,"op":"predict","title":"...","description":"...","tags":["..."],"images_base64":["..."]}`
  - 响应：`{"id":2,"prob":0.12,"gore_prob":0.03,"nsfw_prob":0.09,"corpse_prob":0.01,"corpse_pile_prob":0.0}`
  - 单条请求错误时返回 `{"id":2,"error":"..."}` 而不退出进程。
- **优雅退出 (`shutdown` 或 `stdin` EOF)**：
  - 请求：`{"id":3,"op":"shutdown"}`
  - 响应：`{"id":3,"status":"shutting_down"}`，随后以退出码 `0` 结束进程。
