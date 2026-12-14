use super::cmdline::{resolve_spawn_program, StdioLaunchSpec};
use crate::error::CoreError;
use l4a_logging::process::CommandAudit;
use l4a_protocol::{FilterProbabilities, RawFilterPredictRequest};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio_util::sync::CancellationToken;

const MAX_READY_SCAN_BYTES: usize = 64 * 1024;
const MAX_RESPONSE_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_NOISE_SCAN_BYTES: usize = 64 * 1024;
const MAX_STDERR_TAIL_BYTES: usize = 4096;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_GRACE_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn configure_tokio_cmd(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

#[derive(Debug, Deserialize)]
struct ReadyEvent {
    event: Option<String>,
    model: Option<String>,
    version: Option<String>,
    vision_provider: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct HealthResult {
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

pub(super) enum StdioCallError {
    Transport(CoreError),
    WorkerError(CoreError),
}

pub(super) struct RunningStdioWorker {
    pub(super) spec: StdioLaunchSpec,
    pub(super) child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    pub(super) pid: Option<u32>,
    next_id: u64,
    pub(super) model_name: Option<String>,
    pub(super) model_version: Option<String>,
    pub(super) vision_provider: Option<String>,
    pub(super) stderr_tail: Arc<Mutex<String>>,
}

impl RunningStdioWorker {
    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    pub(super) fn apply_health(&mut self, health: &HealthResult) {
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

pub(super) async fn spawn_worker_process(
    shutdown_token: &CancellationToken,
    purpose: &'static str,
    spec: StdioLaunchSpec,
    program: &str,
    args: &[String],
    cwd: Option<&Path>,
) -> Result<RunningStdioWorker, CoreError> {
    if shutdown_token.is_cancelled() {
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
        () = shutdown_token.cancelled() => {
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

pub(super) async fn send_health(
    shutdown_token: &CancellationToken,
    worker: &mut RunningStdioWorker,
) -> Result<HealthResult, StdioCallError> {
    let req_id = worker.alloc_id();
    let line = serde_json::to_string(&StdioOpRequest {
        id: req_id,
        op: "health",
    })
    .map_err(|e| StdioCallError::Transport(CoreError::Config(e.to_string())))?;
    let val = exchange_jsonl(shutdown_token, worker, req_id, &line).await?;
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

pub(super) async fn send_predict(
    shutdown_token: &CancellationToken,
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
    let val = exchange_jsonl(shutdown_token, worker, req_id, &line).await?;
    serde_json::from_value::<FilterProbabilities>(val).map_err(|e| {
        StdioCallError::Transport(CoreError::Network(format!("解析本地过滤模型输出失败: {e}")))
    })
}

async fn exchange_jsonl(
    shutdown_token: &CancellationToken,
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
        () = shutdown_token.cancelled() => {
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
        () = shutdown_token.cancelled() => {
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

pub(super) async fn shutdown_worker_process(worker: &mut RunningStdioWorker) {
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
