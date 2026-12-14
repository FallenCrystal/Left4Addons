mod batching;
mod cmdline;
#[cfg(test)]
mod tests;
mod transport;

pub(crate) use batching::{
    merge_raw_max, split_images_by_raw_budget, MAX_RAW_PREDICT_IMAGE_BATCH_BYTES,
};
pub use cmdline::{parse_command_line, validate_working_dir};

use crate::engine::EventSink;
use crate::error::CoreError;
use cmdline::StdioLaunchSpec;
use l4a_protocol::{
    CoreEvent, FilterProbabilities, LocalFilterServiceState, LocalFilterStatus,
    RawFilterPredictRequest,
};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use transport::{
    send_health, send_predict, shutdown_worker_process, spawn_worker_process, RunningStdioWorker,
    StdioCallError,
};

const AUTO_RESTART_COOLDOWN: Duration = Duration::from_secs(3);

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
            self.lock_and_emit_status();
        }
        self.enforce_auto_restart_cooldown()?;
        self.start_worker_locked(&mut guard, desired).await?;
        let status = self.snapshot_current_status();
        drop(guard);
        self.emit_status(status);
        Ok(())
    }

    pub async fn status(&self) -> LocalFilterStatus {
        if let Ok(mut guard) = self.worker_lock.try_lock() {
            self.reap_exited_worker(&mut guard);
        }
        self.snapshot_current_status()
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
                    match send_health(&self.shutdown_token, worker).await {
                        Ok(health) => {
                            worker.apply_health(&health);
                            return Ok(self.apply_worker_health(worker));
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
        let mut probe_worker = spawn_worker_process(
            &self.shutdown_token,
            "filter.stdio.probe",
            spec,
            &program,
            &args,
            cwd.as_deref(),
        )
        .await?;
        let health_res = send_health(&self.shutdown_token, &mut probe_worker).await;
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
                match send_health(&self.shutdown_token, worker).await {
                    Ok(health) => {
                        worker.apply_health(&health);
                        let status = self.apply_worker_health(worker);
                        drop(guard);
                        self.emit_status(status.clone());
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
        let status = self.snapshot_current_status();
        drop(guard);
        self.emit_status(status.clone());
        Ok(status)
    }

    pub async fn stop_service(&self) -> Result<LocalFilterStatus, CoreError> {
        let mut guard = self.worker_lock.lock().await;
        self.stop_worker_inner(&mut guard).await;
        let status = self.update_status(|st| {
            st.service_state = LocalFilterServiceState::Stopped;
            st.running_pid = None;
            st.stage_message = None;
        });
        drop(guard);
        self.emit_status(status.clone());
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
        let status = self.update_status(|st| {
            st.service_state = LocalFilterServiceState::Stopped;
            st.running_pid = None;
            st.model_name = None;
            st.model_version = None;
            st.vision_provider = None;
            st.stage_message = None;
            st.last_error = None;
        });
        drop(guard);
        self.emit_status(status);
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
            self.lock_and_emit_status();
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
            self.lock_and_emit_status();
        }

        let first_attempt = {
            let worker = guard.as_mut().unwrap();
            send_predict(&self.shutdown_token, worker, req).await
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
                self.lock_and_emit_status();
                let worker = guard.as_mut().unwrap();
                match send_predict(&self.shutdown_token, worker, req).await {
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

        match spawn_worker_process(
            &self.shutdown_token,
            "filter.stdio.worker",
            spec,
            &program,
            &args,
            cwd.as_deref(),
        )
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
            self.update_and_emit_status(|st| {
                st.service_state = LocalFilterServiceState::Error;
                st.running_pid = None;
                st.stage_message = None;
                st.last_error = Some(err_msg);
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
        self.update_and_emit_status(|st| {
            st.service_state = service_state;
            if !matches!(service_state, LocalFilterServiceState::Running) {
                st.running_pid = None;
            }
            st.stage_message = stage_message;
            if last_error.is_some() {
                st.last_error = last_error;
            }
        });
    }

    fn apply_worker_health(&self, worker: &RunningStdioWorker) -> LocalFilterStatus {
        self.update_status(|st| {
            st.model_name = worker.model_name.clone();
            st.model_version = worker.model_version.clone();
            st.vision_provider = worker.vision_provider.clone();
            st.last_error = None;
        })
    }

    fn snapshot_current_status(&self) -> LocalFilterStatus {
        let st = self.state.lock().unwrap();
        self.snapshot_from_state(&st)
    }

    fn update_status<F>(&self, f: F) -> LocalFilterStatus
    where
        F: FnOnce(&mut CachedStatusState),
    {
        let mut st = self.state.lock().unwrap();
        f(&mut st);
        self.snapshot_from_state(&st)
    }

    fn emit_status(&self, status: LocalFilterStatus) {
        self.events
            .emit(CoreEvent::LocalFilterStatusChanged { status });
    }

    fn lock_and_emit_status(&self) {
        self.emit_status(self.snapshot_current_status());
    }

    fn update_and_emit_status<F>(&self, f: F) -> LocalFilterStatus
    where
        F: FnOnce(&mut CachedStatusState),
    {
        let status = self.update_status(f);
        self.emit_status(status.clone());
        status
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
