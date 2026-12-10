use crate::engine::EventSink;
use crate::error::CoreError;
use l4a_logging::process::CommandAudit;
use l4a_protocol::{
    CoreEvent, FilterProbabilities, LocalFilterServiceState, LocalFilterStatus,
    RawFilterPredictRequest,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio_util::sync::CancellationToken;

pub(crate) const MAX_RAW_PREDICT_IMAGE_BATCH_BYTES: usize = 30 * 1024 * 1024;
const MAX_READY_SCAN_BYTES: usize = 64 * 1024;
const MAX_RESPONSE_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_NOISE_SCAN_BYTES: usize = 64 * 1024;
const MAX_STDERR_TAIL_BYTES: usize = 4096;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_GRACE_TIMEOUT: Duration = Duration::from_secs(2);
const AUTO_RESTART_COOLDOWN: Duration = Duration::from_secs(3);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn configure_tokio_cmd(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

/// Parses a user-supplied command line into `(program, args)` without invoking a shell.
///
/// Supports single-quoted (`'...'`) and double-quoted (`"..."`) segments while preserving
/// unquoted backslashes literally so Windows paths like `C:\Users\...\python.exe` work cleanly.
/// Inside double quotes, `2n` backslashes before `"` emit `n` backslashes and close the quote;
/// `2n+1` backslashes before `"` emit `n` backslashes and a literal `"`.
pub fn parse_command_line(raw: &str) -> Result<(String, Vec<String>), CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Config("未配置本地过滤启动命令".into()));
    }
    if trimmed.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err(CoreError::InvalidInput(
            "本地过滤启动命令不得包含换行或控制字符".into(),
        ));
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut current));
                in_token = false;
            }
            i += 1;
            continue;
        }

        in_token = true;
        if ch == '\'' {
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\'' {
                    closed = true;
                    i += 1;
                    break;
                }
                current.push(chars[i]);
                i += 1;
            }
            if !closed {
                return Err(CoreError::InvalidInput(
                    "本地过滤启动命令中存在未闭合的单引号".into(),
                ));
            }
        } else if ch == '"' {
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\\' {
                    let start = i;
                    while i < chars.len() && chars[i] == '\\' {
                        i += 1;
                    }
                    let count = i - start;
                    if i < chars.len() && chars[i] == '"' {
                        for _ in 0..(count / 2) {
                            current.push('\\');
                        }
                        if count % 2 == 1 {
                            current.push('"');
                            i += 1;
                        } else {
                            closed = true;
                            i += 1;
                            break;
                        }
                    } else {
                        for _ in 0..count {
                            current.push('\\');
                        }
                    }
                } else if chars[i] == '"' {
                    closed = true;
                    i += 1;
                    break;
                } else {
                    current.push(chars[i]);
                    i += 1;
                }
            }
            if !closed {
                return Err(CoreError::InvalidInput(
                    "本地过滤启动命令中存在未闭合的双引号".into(),
                ));
            }
        } else {
            current.push(ch);
            i += 1;
        }
    }

    if in_token {
        tokens.push(current);
    }

    let mut iter = tokens.into_iter();
    let Some(program) = iter.next().filter(|p| !p.trim().is_empty()) else {
        return Err(CoreError::Config("未配置本地过滤启动命令".into()));
    };
    Ok((program, iter.collect()))
}

pub fn validate_working_dir(raw: Option<&str>) -> Result<Option<PathBuf>, CoreError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err(CoreError::InvalidInput(
            "工作目录路径不得包含换行或控制字符".into(),
        ));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_dir() {
        return Err(CoreError::NotFound(format!(
            "本地过滤工作目录不存在: {}",
            path.display()
        )));
    }
    Ok(Some(path))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StdioLaunchSpec {
    command: String,
    working_dir: Option<String>,
}

impl StdioLaunchSpec {
    fn from_raw(command: &str, working_dir: Option<&str>) -> Option<Self> {
        let cmd = command.trim();
        if cmd.is_empty() {
            return None;
        }
        let cwd = working_dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Some(Self {
            command: cmd.to_string(),
            working_dir: cwd,
        })
    }

    fn resolve(&self) -> Result<(String, Vec<String>, Option<PathBuf>), CoreError> {
        let (program, args) = parse_command_line(&self.command)?;
        let cwd = validate_working_dir(self.working_dir.as_deref())?;
        Ok((program, args, cwd))
    }
}

#[derive(Debug, Deserialize)]
struct ReadyEvent {
    event: Option<String>,
    model: Option<String>,
    version: Option<String>,
    vision_provider: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HealthResult {
    status: Option<String>,
    model: Option<String>,
    version: Option<String>,
    vision_provider: Option<String>,
}

#[derive(Serialize)]
struct StdioPredictEnvelope<'a> {
    id: u64,
    op: &'static str,
    #[serde(flatten)]
    payload: &'a RawFilterPredictRequest,
}

#[derive(Serialize)]
struct StdioOpRequest {
    id: u64,
    op: &'static str,
}

enum StdioCallError {
    Transport(CoreError),
    WorkerError(CoreError),
}

struct RunningStdioWorker {
    spec: StdioLaunchSpec,
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    pid: Option<u32>,
    next_id: u64,
    model_name: Option<String>,
    model_version: Option<String>,
    vision_provider: Option<String>,
    stderr_tail: Arc<Mutex<String>>,
}

#[derive(Default)]
struct CachedStatusState {
    service_state: LocalFilterServiceState,
    running_pid: Option<u32>,
    model_name: Option<String>,
    model_version: Option<String>,
    vision_provider: Option<String>,
    stage_message: Option<String>,
    last_error: Option<String>,
}

pub struct LocalFilterManager {
    events: Arc<dyn EventSink>,
    worker_lock: tokio::sync::Mutex<Option<RunningStdioWorker>>,
    desired_launch: RwLock<Option<StdioLaunchSpec>>,
    state: Mutex<CachedStatusState>,
    last_auto_restart_at: Mutex<Option<Instant>>,
    shutdown_token: CancellationToken,
}

impl LocalFilterManager {
    pub fn new(events: Arc<dyn EventSink>) -> Self {
        Self {
            events,
            worker_lock: tokio::sync::Mutex::new(None),
            desired_launch: RwLock::new(None),
            state: Mutex::new(CachedStatusState::default()),
            last_auto_restart_at: Mutex::new(None),
            shutdown_token: CancellationToken::new(),
        }
    }

    pub fn set_launch_config(&self, command: &str, working_dir: Option<&str>) {
        let next = StdioLaunchSpec::from_raw(command, working_dir);
        *self.desired_launch.write().unwrap() = next;
    }

    pub fn is_configured(&self) -> bool {
        self.desired_launch.read().unwrap().is_some()
    }

    pub fn is_running(&self) -> bool {
        if let Ok(mut guard) = self.worker_lock.try_lock() {
            self.reap_exited_worker(&mut guard);
        }
        self.state.lock().unwrap().service_state == LocalFilterServiceState::Running
    }

    pub async fn ensure_started(&self) -> Result<(), CoreError> {
        let mut guard = self.worker_lock.lock().await;
        self.reap_exited_worker(&mut guard);

        let desired = self
            .desired_launch
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| CoreError::Config("未配置本地过滤启动命令".into()))?;

        if guard.as_ref().is_some_and(|w| w.spec == desired) {
            return Ok(());
        }
        if guard.is_some() {
            self.stop_worker_inner(&mut guard).await;
            let status = {
                let st = self.state.lock().unwrap();
                self.snapshot_from_state(&st)
            };
            self.events
                .emit(CoreEvent::LocalFilterStatusChanged { status });
        }
        self.enforce_auto_restart_cooldown()?;
        self.start_worker_locked(&mut guard, desired).await?;
        let status = {
            let st = self.state.lock().unwrap();
            self.snapshot_from_state(&st)
        };
        drop(guard);
        self.events
            .emit(CoreEvent::LocalFilterStatusChanged { status });
        Ok(())
    }

    pub async fn status(&self) -> LocalFilterStatus {
        if let Ok(mut guard) = self.worker_lock.try_lock() {
            self.reap_exited_worker(&mut guard);
        }
        let st = self.state.lock().unwrap();
        self.snapshot_from_state(&st)
    }

    /// Tests a candidate `(command, working_dir)` by confirming `ready` and `health` over JSONL stdio.
    /// If the active worker already matches, waits for it and pings it directly instead of spawning
    /// a duplicate model instance; otherwise runs an ephemeral probe process.
    pub async fn test_command(
        &self,
        command: &str,
        working_dir: Option<&str>,
    ) -> Result<LocalFilterStatus, CoreError> {
        let spec = StdioLaunchSpec::from_raw(command, working_dir)
            .ok_or_else(|| CoreError::Config("未配置本地过滤启动命令".into()))?;
        let (program, args, cwd) = spec.resolve()?;

        // Fast path: if the active configured worker matches this spec and is running, await
        // worker_lock and ping it directly rather than spawning a second heavy ONNX/GPU process.
        let matches_desired = self
            .desired_launch
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|desired| desired == &spec);
        let should_check_active = matches_desired
            && self.state.lock().unwrap().service_state == LocalFilterServiceState::Running;
        if should_check_active {
            let mut guard = self.worker_lock.lock().await;
            self.reap_exited_worker(&mut guard);
            if let Some(worker) = guard.as_mut() {
                if worker.spec == spec {
                    match self.send_health(worker).await {
                        Ok(health) => {
                            worker.apply_health(&health);
                            let mut st = self.state.lock().unwrap();
                            st.model_name = worker.model_name.clone();
                            st.model_version = worker.model_version.clone();
                            st.vision_provider = worker.vision_provider.clone();
                            st.last_error = None;
                            return Ok(self.snapshot_from_state(&st));
                        }
                        Err(StdioCallError::WorkerError(err)) => return Err(err),
                        Err(StdioCallError::Transport(err)) => {
                            self.stop_worker_inner(&mut guard).await;
                            self.emit_stage(
                                LocalFilterServiceState::Error,
                                None,
                                Some(err.to_string()),
                            );
                            return Err(err);
                        }
                    }
                }
            }
        }

        // Ephemeral probe for unsaved draft or stopped worker.
        let mut probe_worker = self
            .spawn_worker_process("filter.stdio.probe", spec, &program, &args, cwd.as_deref())
            .await?;
        let health_res = self.send_health(&mut probe_worker).await;
        shutdown_worker_process(&mut probe_worker).await;

        let health = match health_res {
            Ok(h) => h,
            Err(StdioCallError::Transport(err) | StdioCallError::WorkerError(err)) => {
                return Err(err);
            }
        };
        probe_worker.apply_health(&health);

        Ok(LocalFilterStatus {
            configured: true,
            service_state: LocalFilterServiceState::Stopped,
            running_pid: None,
            model_name: probe_worker.model_name,
            model_version: probe_worker.model_version,
            vision_provider: probe_worker.vision_provider,
            stage_message: None,
            last_error: None,
            cache_generation: None,
        })
    }

    pub async fn start_service(&self) -> Result<LocalFilterStatus, CoreError> {
        *self.last_auto_restart_at.lock().unwrap() = None;
        let mut guard = self.worker_lock.lock().await;
        self.reap_exited_worker(&mut guard);

        let desired = self
            .desired_launch
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| CoreError::Config("未配置本地过滤启动命令".into()))?;

        if let Some(worker) = guard.as_mut() {
            if worker.spec == desired {
                match self.send_health(worker).await {
                    Ok(health) => {
                        worker.apply_health(&health);
                        let status = {
                            let mut st = self.state.lock().unwrap();
                            st.model_name = worker.model_name.clone();
                            st.model_version = worker.model_version.clone();
                            st.vision_provider = worker.vision_provider.clone();
                            st.last_error = None;
                            self.snapshot_from_state(&st)
                        };
                        drop(guard);
                        self.events.emit(CoreEvent::LocalFilterStatusChanged {
                            status: status.clone(),
                        });
                        return Ok(status);
                    }
                    Err(_) => {
                        self.stop_worker_inner(&mut guard).await;
                    }
                }
            } else {
                self.stop_worker_inner(&mut guard).await;
            }
        }

        self.start_worker_locked(&mut guard, desired).await?;
        let status = {
            let st = self.state.lock().unwrap();
            self.snapshot_from_state(&st)
        };
        drop(guard);
        self.events.emit(CoreEvent::LocalFilterStatusChanged {
            status: status.clone(),
        });
        Ok(status)
    }

    pub async fn stop_service(&self) -> Result<LocalFilterStatus, CoreError> {
        let mut guard = self.worker_lock.lock().await;
        self.stop_worker_inner(&mut guard).await;
        let status = {
            let mut st = self.state.lock().unwrap();
            st.service_state = LocalFilterServiceState::Stopped;
            st.running_pid = None;
            st.stage_message = None;
            self.snapshot_from_state(&st)
        };
        drop(guard);
        self.events.emit(CoreEvent::LocalFilterStatusChanged {
            status: status.clone(),
        });
        Ok(status)
    }

    pub async fn stop_if_launch_mismatched(&self, keep_running: bool) {
        *self.last_auto_restart_at.lock().unwrap() = None;
        let mut guard = self.worker_lock.lock().await;
        self.reap_exited_worker(&mut guard);
        let desired = self.desired_launch.read().unwrap().clone();
        let should_stop = match (guard.as_ref(), desired.as_ref()) {
            (Some(_), _) if !keep_running => true,
            (Some(worker), Some(spec)) => &worker.spec != spec,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if should_stop {
            self.stop_worker_inner(&mut guard).await;
        }
        if guard.is_some() {
            return;
        }
        let status = {
            let mut st = self.state.lock().unwrap();
            st.service_state = LocalFilterServiceState::Stopped;
            st.running_pid = None;
            st.model_name = None;
            st.model_version = None;
            st.vision_provider = None;
            st.stage_message = None;
            st.last_error = None;
            self.snapshot_from_state(&st)
        };
        drop(guard);
        self.events
            .emit(CoreEvent::LocalFilterStatusChanged { status });
    }

    pub async fn shutdown(&self) {
        self.shutdown_token.cancel();
        if let Ok(mut guard) =
            tokio::time::timeout(Duration::from_secs(5), self.worker_lock.lock()).await
        {
            self.stop_worker_inner(&mut guard).await;
        }
        let mut st = self.state.lock().unwrap();
        st.service_state = LocalFilterServiceState::Stopped;
        st.running_pid = None;
        st.stage_message = None;
    }

    pub async fn predict_local(
        &self,
        title: &str,
        description: Option<&str>,
        tags: &[String],
        images_base64: &[String],
        auto_start: bool,
    ) -> Result<FilterProbabilities, CoreError> {
        let effective_imgs: Vec<String> = images_base64
            .iter()
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .collect();
        let sub_batches =
            split_images_by_raw_budget(&effective_imgs, MAX_RAW_PREDICT_IMAGE_BATCH_BYTES);
        let mut parts = Vec::with_capacity(sub_batches.len());

        for sub_imgs in sub_batches {
            let count = sub_imgs.len();
            let req = RawFilterPredictRequest {
                title: (!title.trim().is_empty()).then(|| title.to_string()),
                description: description
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                tags: tags.to_vec(),
                image_base64: None,
                images_base64: sub_imgs,
            };
            let probs = self.predict_raw(&req, auto_start).await?;
            parts.push((count, probs));
        }

        Ok(merge_raw_max(parts))
    }

    pub async fn predict_raw(
        &self,
        req: &RawFilterPredictRequest,
        auto_start: bool,
    ) -> Result<FilterProbabilities, CoreError> {
        let image_count = req.images_base64.len() + usize::from(req.image_base64.is_some());
        let mut guard = self.worker_lock.lock().await;
        self.reap_exited_worker(&mut guard);

        let desired = self
            .desired_launch
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| CoreError::Config("未配置本地过滤启动命令".into()))?;

        if guard.as_ref().is_some_and(|w| w.spec != desired) {
            self.stop_worker_inner(&mut guard).await;
            let status = {
                let st = self.state.lock().unwrap();
                self.snapshot_from_state(&st)
            };
            self.events
                .emit(CoreEvent::LocalFilterStatusChanged { status });
        }

        if guard.is_none() {
            if !auto_start {
                return Err(CoreError::InvalidInput(
                    "本地过滤进程未运行，请先在设置中启动或开启自动启动".into(),
                ));
            }
            self.enforce_auto_restart_cooldown()?;
            self.start_worker_locked(&mut guard, desired.clone())
                .await?;
            let status = {
                let st = self.state.lock().unwrap();
                self.snapshot_from_state(&st)
            };
            self.events
                .emit(CoreEvent::LocalFilterStatusChanged { status });
        }

        let first_attempt = {
            let worker = guard.as_mut().unwrap();
            self.send_predict(worker, req).await
        };

        let mut probs = match first_attempt {
            Ok(probs) => probs,
            Err(StdioCallError::WorkerError(err)) => return Err(err),
            Err(StdioCallError::Transport(err)) => {
                if self.shutdown_token.is_cancelled() {
                    return Err(err);
                }
                self.stop_worker_inner(&mut guard).await;
                self.emit_stage(LocalFilterServiceState::Error, None, Some(err.to_string()));
                if !auto_start {
                    return Err(err);
                }
                if self.enforce_auto_restart_cooldown().is_err() {
                    return Err(err);
                }
                self.start_worker_locked(&mut guard, desired).await?;
                let status = {
                    let st = self.state.lock().unwrap();
                    self.snapshot_from_state(&st)
                };
                self.events
                    .emit(CoreEvent::LocalFilterStatusChanged { status });
                let worker = guard.as_mut().unwrap();
                match self.send_predict(worker, req).await {
                    Ok(probs) => probs,
                    Err(StdioCallError::Transport(retry_err)) => {
                        self.stop_worker_inner(&mut guard).await;
                        self.emit_stage(
                            LocalFilterServiceState::Error,
                            None,
                            Some(retry_err.to_string()),
                        );
                        return Err(retry_err);
                    }
                    Err(StdioCallError::WorkerError(retry_err)) => return Err(retry_err),
                }
            }
        };

        probs.infer_stock_corpse_review(image_count);
        Ok(probs)
    }

    fn enforce_auto_restart_cooldown(&self) -> Result<(), CoreError> {
        let recovering = self.state.lock().unwrap().service_state == LocalFilterServiceState::Error;
        if recovering {
            let mut last = self.last_auto_restart_at.lock().unwrap();
            if last.is_some_and(|t| t.elapsed() < AUTO_RESTART_COOLDOWN) {
                return Err(CoreError::Network(
                    "本地过滤进程异常退出，自动重启冷却中 (3s)，请稍后重试".into(),
                ));
            }
            *last = Some(Instant::now());
        }
        Ok(())
    }

    async fn start_worker_locked(
        &self,
        guard: &mut Option<RunningStdioWorker>,
        spec: StdioLaunchSpec,
    ) -> Result<(), CoreError> {
        let (program, args, cwd) = match spec.resolve() {
            Ok(resolved) => resolved,
            Err(err) => {
                self.emit_stage(LocalFilterServiceState::Error, None, Some(err.to_string()));
                return Err(err);
            }
        };

        self.emit_stage(
            LocalFilterServiceState::Starting,
            Some("正在启动本地过滤进程并加载模型...".into()),
            None,
        );

        match self
            .spawn_worker_process("filter.stdio.worker", spec, &program, &args, cwd.as_deref())
            .await
        {
            Ok(worker) => {
                let mut st = self.state.lock().unwrap();
                st.service_state = LocalFilterServiceState::Running;
                st.running_pid = worker.pid;
                st.model_name = worker.model_name.clone();
                st.model_version = worker.model_version.clone();
                st.vision_provider = worker.vision_provider.clone();
                st.stage_message = None;
                st.last_error = None;
                *guard = Some(worker);
                Ok(())
            }
            Err(err) => {
                self.emit_stage(LocalFilterServiceState::Error, None, Some(err.to_string()));
                *self.last_auto_restart_at.lock().unwrap() = Some(Instant::now());
                Err(err)
            }
        }
    }

    async fn spawn_worker_process(
        &self,
        purpose: &'static str,
        spec: StdioLaunchSpec,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<RunningStdioWorker, CoreError> {
        if self.shutdown_token.is_cancelled() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "应用正在关闭，已取消本地过滤进程启动",
            )));
        }
        let spawn_program = resolve_spawn_program(program, cwd);
        let mut cmd = tokio::process::Command::new(&spawn_program);
        cmd.args(args)
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        configure_tokio_cmd(&mut cmd);

        let audit = CommandAudit::start(purpose, cmd.as_std());
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                audit.finish_error(&err);
                return Err(CoreError::Unsupported(format!(
                    "无法启动本地过滤命令 ({program}): {err}"
                )));
            }
        };
        let pid = child.id();
        audit.finish_spawned(pid);

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::Io(std::io::Error::other("无法打开过滤进程标准输入管道")))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::Io(std::io::Error::other("无法捕获过滤进程标准输出")))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| CoreError::Io(std::io::Error::other("无法捕获过滤进程错误输出")))?;

        let stderr_tail = Arc::new(Mutex::new(String::new()));
        let stderr_tail_writer = stderr_tail.clone();
        let stderr_task = tokio::spawn(async move {
            let mut stderr = stderr;
            let mut buf = [0u8; 4096];
            let mut pending_line = String::new();
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) | Err(_) => {
                        log_worker_stderr_line(pid, &pending_line);
                        break;
                    }
                    Ok(n) => {
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        pending_line.push_str(&chunk);
                        while let Some(pos) = pending_line.find('\n') {
                            log_worker_stderr_line(pid, &pending_line[..pos]);
                            pending_line.drain(..=pos);
                        }
                        if pending_line.len() > MAX_STDERR_TAIL_BYTES {
                            log_worker_stderr_line(pid, &pending_line);
                            pending_line.clear();
                        }
                        let mut guard = stderr_tail_writer.lock().unwrap();
                        guard.push_str(&chunk);
                        if guard.len() > MAX_STDERR_TAIL_BYTES {
                            let excess = guard.len() - MAX_STDERR_TAIL_BYTES;
                            let cut = guard
                                .char_indices()
                                .find(|&(idx, _)| idx >= excess)
                                .map(|(idx, _)| idx)
                                .unwrap_or(guard.len());
                            guard.drain(..cut);
                        }
                    }
                }
            }
        });

        let mut reader = BufReader::new(stdout);
        let ready_res = tokio::select! {
            biased;
            () = self.shutdown_token.cancelled() => {
                Err(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "应用正在关闭，已取消本地过滤进程启动",
                )))
            }
            res = tokio::time::timeout(STARTUP_TIMEOUT, read_ready_event(&mut reader)) => {
                match res {
                    Ok(inner) => inner,
                    Err(_) => Err(CoreError::Network("等待本地过滤进程就绪超时 (30s)".into())),
                }
            }
        };

        let ready = match ready_res {
            Ok(ev) => ev,
            Err(err) => {
                drop(stdin);
                let _ = child.kill().await;
                let _ = child.wait().await;
                let _ = tokio::time::timeout(Duration::from_millis(200), stderr_task).await;
                let tail = stderr_tail.lock().unwrap().trim().to_string();
                let detail = if tail.is_empty() {
                    err.to_string()
                } else {
                    format!("{err}: {tail}")
                };
                return Err(CoreError::Unsupported(detail));
            }
        };

        Ok(RunningStdioWorker {
            spec,
            child,
            stdin: Some(stdin),
            stdout: reader,
            pid,
            next_id: 1,
            model_name: ready.model,
            model_version: ready.version,
            vision_provider: ready.vision_provider,
            stderr_tail,
        })
    }

    async fn send_health(
        &self,
        worker: &mut RunningStdioWorker,
    ) -> Result<HealthResult, StdioCallError> {
        let req_id = worker.alloc_id();
        let line = serde_json::to_string(&StdioOpRequest {
            id: req_id,
            op: "health",
        })
        .map_err(|e| StdioCallError::Transport(CoreError::Config(e.to_string())))?;
        let val = self.exchange_jsonl(worker, req_id, &line).await?;
        let health: HealthResult = serde_json::from_value(val).map_err(|e| {
            StdioCallError::Transport(CoreError::Network(format!(
                "解析本地过滤进程健康检查响应失败: {e}"
            )))
        })?;
        if health.status.as_deref() != Some("ok") {
            return Err(StdioCallError::WorkerError(CoreError::Network(format!(
                "本地过滤进程健康检查返回异常状态: {:?}",
                health.status
            ))));
        }
        Ok(health)
    }

    async fn send_predict(
        &self,
        worker: &mut RunningStdioWorker,
        req: &RawFilterPredictRequest,
    ) -> Result<FilterProbabilities, StdioCallError> {
        let req_id = worker.alloc_id();
        let line = serde_json::to_string(&StdioPredictEnvelope {
            id: req_id,
            op: "predict",
            payload: req,
        })
        .map_err(|e| StdioCallError::Transport(CoreError::Config(e.to_string())))?;
        let val = self.exchange_jsonl(worker, req_id, &line).await?;
        serde_json::from_value::<FilterProbabilities>(val).map_err(|e| {
            StdioCallError::Transport(CoreError::Network(format!("解析本地过滤模型输出失败: {e}")))
        })
    }

    async fn exchange_jsonl(
        &self,
        worker: &mut RunningStdioWorker,
        expected_id: u64,
        json_line: &str,
    ) -> Result<serde_json::Value, StdioCallError> {
        let Some(ref mut stdin) = worker.stdin else {
            return Err(StdioCallError::Transport(CoreError::Network(
                "本地过滤进程标准输入已关闭".into(),
            )));
        };

        let write_fut = async {
            stdin.write_all(json_line.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            stdin.flush().await
        };
        tokio::select! {
            biased;
            () = self.shutdown_token.cancelled() => {
                return Err(StdioCallError::Transport(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "操作在应用退出时被取消",
                ))));
            }
            res = tokio::time::timeout(REQUEST_TIMEOUT, write_fut) => {
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        return Err(StdioCallError::Transport(CoreError::Network(format!(
                            "写入本地过滤进程 stdin 失败: {err}"
                        ))));
                    }
                    Err(_) => {
                        return Err(StdioCallError::Transport(CoreError::Network(
                            "写入本地过滤进程 stdin 超时".into(),
                        )));
                    }
                }
            }
        }

        let val = tokio::select! {
            biased;
            () = self.shutdown_token.cancelled() => {
                return Err(StdioCallError::Transport(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "操作在应用退出时被取消",
                ))));
            }
            res = tokio::time::timeout(REQUEST_TIMEOUT, read_json_response(&mut worker.stdout)) => {
                match res {
                    Ok(Ok(val)) => val,
                    Ok(Err(err)) => {
                        let tail = worker.stderr_tail.lock().unwrap().trim().to_string();
                        let msg = if tail.is_empty() {
                            err.to_string()
                        } else {
                            format!("{err}: {tail}")
                        };
                        return Err(StdioCallError::Transport(CoreError::Network(msg)));
                    }
                    Err(_) => {
                        return Err(StdioCallError::Transport(CoreError::Network(
                            "等待本地过滤进程推理响应超时 (30s)".into(),
                        )));
                    }
                }
            }
        };

        if val.get("id").and_then(serde_json::Value::as_u64) != Some(expected_id) {
            return Err(StdioCallError::Transport(CoreError::Network(format!(
                "本地过滤进程响应 ID 不匹配（期望 {expected_id}）"
            ))));
        }

        if let Some(err_msg) = val.get("error").and_then(serde_json::Value::as_str) {
            return Err(StdioCallError::WorkerError(CoreError::Network(format!(
                "本地过滤进程返回错误: {err_msg}"
            ))));
        }

        Ok(val)
    }

    fn reap_exited_worker(&self, guard: &mut Option<RunningStdioWorker>) {
        let exited = if let Some(ref mut w) = *guard {
            match w.child.try_wait() {
                Ok(Some(status)) => {
                    let tail = w.stderr_tail.lock().unwrap().trim().to_string();
                    Some(if tail.is_empty() {
                        format!("本地过滤进程已退出 ({status})")
                    } else {
                        format!("本地过滤进程异常退出 ({status}): {tail}")
                    })
                }
                Ok(None) => None,
                Err(err) => Some(format!("检测本地过滤进程状态失败: {err}")),
            }
        } else {
            None
        };

        if let Some(err_msg) = exited {
            *guard = None;
            let status_snapshot = {
                let mut st = self.state.lock().unwrap();
                st.service_state = LocalFilterServiceState::Error;
                st.running_pid = None;
                st.stage_message = None;
                st.last_error = Some(err_msg);
                self.snapshot_from_state(&st)
            };
            self.events.emit(CoreEvent::LocalFilterStatusChanged {
                status: status_snapshot,
            });
        }
    }

    async fn stop_worker_inner(&self, guard: &mut Option<RunningStdioWorker>) {
        if let Some(mut worker) = guard.take() {
            shutdown_worker_process(&mut worker).await;
            let mut st = self.state.lock().unwrap();
            st.service_state = LocalFilterServiceState::Stopped;
            st.running_pid = None;
            st.model_name = None;
            st.model_version = None;
            st.vision_provider = None;
            st.stage_message = None;
        }
    }

    fn emit_stage(
        &self,
        service_state: LocalFilterServiceState,
        stage_message: Option<String>,
        last_error: Option<String>,
    ) {
        if let Some(err) = last_error.as_deref() {
            tracing::warn!(
                state = ?service_state,
                stage = stage_message.as_deref().unwrap_or_default(),
                error = %err,
                "Local filter stdio worker stage changed (with error)"
            );
        } else {
            tracing::info!(
                state = ?service_state,
                stage = stage_message.as_deref().unwrap_or_default(),
                "Local filter stdio worker stage changed"
            );
        }
        let status = {
            let mut st = self.state.lock().unwrap();
            st.service_state = service_state;
            if !matches!(service_state, LocalFilterServiceState::Running) {
                st.running_pid = None;
            }
            st.stage_message = stage_message;
            if last_error.is_some() {
                st.last_error = last_error;
            }
            self.snapshot_from_state(&st)
        };
        self.events
            .emit(CoreEvent::LocalFilterStatusChanged { status });
    }

    fn snapshot_from_state(&self, st: &CachedStatusState) -> LocalFilterStatus {
        LocalFilterStatus {
            configured: self.is_configured(),
            service_state: st.service_state,
            running_pid: st.running_pid,
            model_name: st.model_name.clone(),
            model_version: st.model_version.clone(),
            vision_provider: st.vision_provider.clone(),
            stage_message: st.stage_message.clone(),
            last_error: st.last_error.clone(),
            cache_generation: None,
        }
    }
}

impl RunningStdioWorker {
    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn apply_health(&mut self, health: &HealthResult) {
        if health.model.is_some() {
            self.model_name = health.model.clone();
        }
        if health.version.is_some() {
            self.model_version = health.version.clone();
        }
        if health.vision_provider.is_some() {
            self.vision_provider = health.vision_provider.clone();
        }
    }
}

async fn shutdown_worker_process(worker: &mut RunningStdioWorker) {
    if let Some(mut stdin) = worker.stdin.take() {
        let shutdown_line = format!("{{\"id\":{},\"op\":\"shutdown\"}}\n", worker.alloc_id());
        let _ = tokio::time::timeout(Duration::from_millis(500), async {
            let _ = stdin.write_all(shutdown_line.as_bytes()).await;
            let _ = stdin.flush().await;
        })
        .await;
        drop(stdin);
    }
    if tokio::time::timeout(SHUTDOWN_GRACE_TIMEOUT, worker.child.wait())
        .await
        .is_err()
    {
        let _ = worker.child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), worker.child.wait()).await;
    }
}

async fn read_bounded_line(
    reader: &mut BufReader<ChildStdout>,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<usize, CoreError> {
    buf.clear();
    let mut limited = reader.take(max_bytes as u64 + 1);
    let n = limited.read_until(b'\n', buf).await?;
    if n > max_bytes {
        return Err(CoreError::Network(format!(
            "本地过滤进程输出单行超出上限 ({max_bytes} B)"
        )));
    }
    Ok(n)
}

async fn read_ready_event(reader: &mut BufReader<ChildStdout>) -> Result<ReadyEvent, CoreError> {
    let mut scanned = 0usize;
    let mut buf = Vec::with_capacity(512);
    loop {
        let remaining = MAX_READY_SCAN_BYTES.saturating_sub(scanned);
        if remaining == 0 {
            return Err(CoreError::Unsupported(
                "本地过滤进程启动输出超出 64 KiB 仍未收到 ready 就绪事件".into(),
            ));
        }
        let n = read_bounded_line(reader, &mut buf, remaining).await?;
        if n == 0 {
            return Err(CoreError::Unsupported(
                "本地过滤进程在就绪前提前退出".into(),
            ));
        }
        scanned += n;
        let line = String::from_utf8_lossy(&buf);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(ev) = serde_json::from_str::<ReadyEvent>(trimmed) {
            if ev.event.as_deref() == Some("ready") {
                return Ok(ev);
            }
        }
        tracing::warn!(
            target: "l4a::filter_worker",
            line = %l4a_logging::redact::truncate(trimmed, 400),
            "Ignored non-ready stdout line while waiting for local filter startup"
        );
    }
}

async fn read_json_response(
    reader: &mut BufReader<ChildStdout>,
) -> Result<serde_json::Value, CoreError> {
    let mut noise_bytes = 0usize;
    let mut buf = Vec::with_capacity(1024);
    loop {
        let n = read_bounded_line(reader, &mut buf, MAX_RESPONSE_LINE_BYTES).await?;
        if n == 0 {
            return Err(CoreError::Network("本地过滤进程 stdout 已提前关闭".into()));
        }
        let line = String::from_utf8_lossy(&buf);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if val.is_object() {
                return Ok(val);
            }
        }
        noise_bytes = noise_bytes.saturating_add(n);
        tracing::warn!(
            target: "l4a::filter_worker",
            line = %l4a_logging::redact::truncate(trimmed, 400),
            "Ignored non-JSON stdout line from local filter worker"
        );
        if noise_bytes > MAX_NOISE_SCAN_BYTES {
            return Err(CoreError::Network(
                "本地过滤进程持续输出非 JSON 杂讯，已中止本次请求".into(),
            ));
        }
    }
}

fn log_worker_stderr_line(pid: Option<u32>, line: &str) {
    let line = line.trim();
    if !line.is_empty() {
        tracing::info!(
            target: "l4a::filter_worker",
            pid,
            "{}",
            l4a_logging::redact::truncate(line, 1000)
        );
    }
}

pub(crate) fn split_images_by_raw_budget(
    images_base64: &[String],
    max_raw_bytes: usize,
) -> Vec<Vec<String>> {
    if images_base64.is_empty() {
        return vec![Vec::new()];
    }
    let mut batches: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut current_bytes: usize = 0;

    for img in images_base64 {
        let est_raw = img.len().saturating_mul(3) / 4;
        if !current.is_empty() && current_bytes.saturating_add(est_raw) > max_raw_bytes {
            batches.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current_bytes = current_bytes.saturating_add(est_raw);
        current.push(img.clone());
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

// A raw endpoint owns its calibration and exposes no raw gallery rows.
pub(crate) fn merge_raw_max(parts: Vec<(usize, FilterProbabilities)>) -> FilterProbabilities {
    let mut parts = parts.into_iter();
    let Some((count, mut merged)) = parts.next() else {
        return FilterProbabilities::default();
    };
    merged.corpse_image_indices.retain(|&index| index < count);
    if parts.len() == 0 {
        return merged;
    }
    let mut aligned = count == merged.per_image_probs.len();
    let max_optional = |a: Option<f32>, b: Option<f32>| match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let mut fusion_prob = merged.fusion_score();
    let mut offset = count;
    for (count, part) in parts {
        fusion_prob = fusion_prob.max(part.fusion_score());
        merged.merge_corpse_scores(&part, offset, count);
        offset += count;
        merged.gore_prob = merged.gore_prob.max(part.gore_prob);
        merged.nsfw_prob = merged.nsfw_prob.max(part.nsfw_prob);
        merged.image_prob = max_optional(merged.image_prob, part.image_prob);
        merged.image_gore_prob = max_optional(merged.image_gore_prob, part.image_gore_prob);
        merged.image_nsfw_prob = max_optional(merged.image_nsfw_prob, part.image_nsfw_prob);
        aligned &= count == part.per_image_probs.len();
        merged.per_image_probs.extend(part.per_image_probs);
    }
    if !aligned {
        merged.per_image_probs.clear();
    }
    merged.set_fusion_score(fusion_prob);
    merged
}

fn resolve_spawn_program(program: &str, cwd: Option<&Path>) -> PathBuf {
    let p = Path::new(program);
    if let Some(dir) = cwd {
        if p.is_relative() && (program.contains('/') || program.contains('\\')) {
            return dir.join(p);
        }
    }
    p.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_command_line_handles_windows_paths_quotes_and_rejects_invalid_input() {
        let (prog, args) = parse_command_line(
            r#"C:\Users\Alice\Left4Filters\.venv\Scripts\python.exe "D:\My Models\Left4Filters\deploy\l4filter.py" --stdio --vision-provider cuda"#,
        )
        .unwrap();
        assert_eq!(
            prog,
            r"C:\Users\Alice\Left4Filters\.venv\Scripts\python.exe"
        );
        assert_eq!(
            args,
            vec![
                r"D:\My Models\Left4Filters\deploy\l4filter.py",
                "--stdio",
                "--vision-provider",
                "cuda"
            ]
        );

        let (prog2, args2) =
            parse_command_line(r#"'/opt/my filters/python' --model-dir "C:\dir\\" --threads 4"#)
                .unwrap();
        assert_eq!(prog2, "/opt/my filters/python");
        assert_eq!(args2, vec!["--model-dir", r"C:\dir\", "--threads", "4"]);

        let (prog3, args3) = parse_command_line(r#"python -c "print(\"hi\")""#).unwrap();
        assert_eq!(prog3, "python");
        assert_eq!(args3, vec!["-c", r#"print("hi")"#]);

        assert!(parse_command_line("").is_err());
        assert!(parse_command_line("   ").is_err());
        assert!(parse_command_line("python --stdio\nrm -rf /").is_err());
        assert!(parse_command_line(r#"python "unclosed"#).is_err());
        assert!(parse_command_line("python 'unclosed").is_err());
    }

    #[test]
    fn resolve_spawn_program_joins_relative_paths_with_cwd_and_leaves_bare_names_alone() {
        let cwd = Path::new("/opt/Left4Filters/deploy");
        assert_eq!(
            resolve_spawn_program("python", Some(cwd)),
            PathBuf::from("python")
        );
        assert_eq!(
            resolve_spawn_program("../.venv/bin/python", Some(cwd)),
            PathBuf::from("/opt/Left4Filters/deploy/../.venv/bin/python")
        );
        assert_eq!(
            resolve_spawn_program(r"..\.venv\Scripts\python.exe", Some(cwd)),
            cwd.join(r"..\.venv\Scripts\python.exe")
        );
        assert_eq!(
            resolve_spawn_program("/usr/bin/python3", Some(cwd)),
            PathBuf::from("/usr/bin/python3")
        );
        assert_eq!(
            resolve_spawn_program("./worker.sh", None),
            PathBuf::from("./worker.sh")
        );
    }
}
