use super::codec::{lock_unpoisoned, read_unpoisoned, write_unpoisoned};
use rusqlite::{Connection, InterruptHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum QueryAbortedError {
    #[error("查询已取消")]
    Cancelled,
    #[error("查询执行超时")]
    Timeout,
    #[error("搜索服务繁忙，请稍后重试")]
    Busy,
}

/// Live startup migration phase reporter and cooperative shutdown token.
#[derive(Default)]
pub struct MigrationProgress {
    phase: RwLock<String>,
    aborted: AtomicBool,
}

impl MigrationProgress {
    pub fn new(initial: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            phase: RwLock::new(initial.into()),
            aborted: AtomicBool::new(false),
        })
    }

    pub fn set(&self, msg: impl Into<String>) {
        let mut guard = write_unpoisoned(&self.phase);
        *guard = msg.into();
    }

    pub fn get(&self) -> String {
        read_unpoisoned(&self.phase).clone()
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::Release);
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct CancelState {
    cancelled: bool,
    interrupt: Option<InterruptHandle>,
}

/// Thread-safe cooperative and SQLite-interrupt cancellation token for long-running read queries.
#[derive(Clone, Default)]
pub struct QueryCancelToken {
    flag: Arc<AtomicBool>,
    state: Arc<Mutex<CancelState>>,
}

impl QueryCancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
        let mut state = lock_unpoisoned(&self.state);
        state.cancelled = true;
        // Invoke `sqlite3_interrupt` while still holding `state` so `InterruptBinding::drop`
        // cannot return the underlying connection to the pool before the interrupt finishes.
        if let Some(handle) = state.interrupt.take() {
            handle.interrupt();
        }
    }

    pub(super) fn bind(&self, conn: &Connection) -> anyhow::Result<InterruptBinding> {
        let mut state = lock_unpoisoned(&self.state);
        if state.cancelled || self.flag.load(Ordering::Acquire) {
            return Err(QueryAbortedError::Cancelled.into());
        }
        state.interrupt = Some(conn.get_interrupt_handle());
        Ok(InterruptBinding {
            state: Arc::clone(&self.state),
        })
    }
}

pub(super) struct InterruptBinding {
    state: Arc<Mutex<CancelState>>,
}

impl Drop for InterruptBinding {
    fn drop(&mut self) {
        let mut state = lock_unpoisoned(&self.state);
        state.interrupt = None;
    }
}

/// Registers `sqlite3_progress_handler` so a cancel signal that fires between
/// statements (when SQLite clears `sqlite3_interrupt`) still aborts the next VDBE run.
pub(super) struct ProgressHandlerGuard<'a> {
    conn: &'a Connection,
}

impl<'a> ProgressHandlerGuard<'a> {
    pub(super) fn install(conn: &'a Connection, cancel: &QueryCancelToken) -> Self {
        const PROGRESS_HANDLER_VM_STEPS: std::ffi::c_int = 1_000;
        let flag = Arc::clone(&cancel.flag);
        conn.progress_handler(
            PROGRESS_HANDLER_VM_STEPS,
            Some(move || flag.load(Ordering::Acquire)),
        );
        Self { conn }
    }
}

impl Drop for ProgressHandlerGuard<'_> {
    fn drop(&mut self) {
        self.conn.progress_handler(0, None::<fn() -> bool>);
    }
}

pub(super) struct CancelOnDrop {
    token: QueryCancelToken,
    armed: bool,
}

impl CancelOnDrop {
    pub(super) fn new(token: QueryCancelToken) -> Self {
        Self { token, armed: true }
    }

    pub(super) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.token.cancel();
        }
    }
}
