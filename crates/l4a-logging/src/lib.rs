//! Shared logging for the Left4Addons desktop engine and the `l4a-server` catalog service.
//!
//! * Records (local date + time) are written to `<dir>/<stem>.YYYY-MM-DD.log` (UTC date) and,
//!   optionally, to the console. Files roll daily at 00:00 UTC via `tracing-appender`, which
//!   also prunes the oldest ones.
//! * [`http`] and [`process`] provide audited wrappers for outbound network requests and
//!   external commands; [`redact`] masks credentials in URLs and command lines.
//! * Records emitted through the `log` crate (e.g. by Tauri) are bridged into the same sinks,
//!   and panics are written to the log before the default hook runs.
//!
//! The filter is read from `L4A_LOG` (falling back to `RUST_LOG`), e.g.
//! `L4A_LOG=info,l4a::net=debug`.

pub mod http;
pub mod process;
pub mod redact;

use chrono::Local;
use std::fmt;
use std::io;
use std::path::PathBuf;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

/// Environment variable holding the log filter directives.
pub const LOG_ENV_VAR: &str = "L4A_LOG";
/// Default number of daily log files to keep.
pub const DEFAULT_KEEP_FILES: usize = 30;
/// Default filter used when neither `L4A_LOG` nor `RUST_LOG` is set.
pub const DEFAULT_DIRECTIVES: &str = "info";

/// Where console output goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleTarget {
    None,
    Stdout,
    Stderr,
}

/// Options for [`init`].
#[derive(Debug, Clone)]
pub struct LogOptions {
    /// Directory for the log files. Created if missing.
    pub dir: PathBuf,
    /// Log file name prefix, e.g. `l4a` or `l4a-server`.
    pub file_stem: String,
    /// Application name and version, logged at startup.
    pub app_label: String,
    /// Filter directives used when no environment override is present.
    pub default_directives: String,
    /// Number of daily log files to keep (`0` = unlimited).
    pub keep_files: usize,
    pub console: ConsoleTarget,
}

impl LogOptions {
    pub fn new(dir: impl Into<PathBuf>, file_stem: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            file_stem: file_stem.into(),
            app_label: String::new(),
            default_directives: DEFAULT_DIRECTIVES.into(),
            keep_files: DEFAULT_KEEP_FILES,
            console: ConsoleTarget::Stderr,
        }
    }
}

/// Handle describing the initialized logging session.
#[derive(Debug)]
pub struct LogSession {
    /// Log directory.
    pub dir: PathBuf,
    /// Whether file logging is active (false if the directory was not writable).
    pub file_logging: bool,
    /// Whether this call installed the global subscriber (false if one already existed).
    pub installed: bool,
}

/// Local-time timestamps with date, e.g. `2026-11-26 20:55:12.123 -08:00`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalTimer;

impl FormatTime for LocalTimer {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        write!(w, "{}", Local::now().format("%Y-%m-%d %H:%M:%S%.3f %:z"))
    }
}

fn build_filter(default_directives: &str) -> EnvFilter {
    for var in [LOG_ENV_VAR, "RUST_LOG"] {
        if let Ok(value) = std::env::var(var) {
            if let Ok(filter) = EnvFilter::try_new(value.trim()) {
                if !value.trim().is_empty() {
                    return filter;
                }
            }
        }
    }
    EnvFilter::try_new(default_directives).unwrap_or_else(|_| EnvFilter::new(DEFAULT_DIRECTIVES))
}

fn open_appender(opts: &LogOptions) -> Result<RollingFileAppender, String> {
    let mut builder = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(&opts.file_stem)
        .filename_suffix("log");
    if opts.keep_files > 0 {
        builder = builder.max_log_files(opts.keep_files);
    }
    builder.build(&opts.dir).map_err(|err| err.to_string())
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string panic payload>".into());
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_default();
        let thread = std::thread::current();
        tracing::error!(
            target: "l4a::panic",
            thread = thread.name().unwrap_or("<unnamed>"),
            location = %location,
            backtrace = %std::backtrace::Backtrace::capture(),
            "Thread panicked: {payload}"
        );
        previous(info);
    }));
}

/// Installs the global subscriber with console + daily-rolling file output.
///
/// File logging problems never abort startup: they are reported on stderr and in the console
/// log, and the session continues with console output only.
pub fn init(opts: LogOptions) -> LogSession {
    let (appender, file_error) = match open_appender(&opts) {
        Ok(appender) => (Some(appender), None),
        Err(err) => (None, Some(err)),
    };

    let file_layer = appender.map(|appender| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_timer(LocalTimer)
            .with_target(true)
            .with_thread_names(true)
            .with_writer(appender)
    });
    let stdout_layer = (opts.console == ConsoleTarget::Stdout).then(|| {
        tracing_subscriber::fmt::layer()
            .with_timer(LocalTimer)
            .with_writer(io::stdout)
    });
    let stderr_layer = (opts.console == ConsoleTarget::Stderr).then(|| {
        tracing_subscriber::fmt::layer()
            .with_timer(LocalTimer)
            .with_writer(io::stderr)
    });

    let installed = tracing_subscriber::registry()
        .with(build_filter(&opts.default_directives))
        .with(file_layer)
        .with(stdout_layer)
        .with(stderr_layer)
        .try_init()
        .is_ok();
    if installed {
        install_panic_hook();
    }

    if let Some(err) = &file_error {
        eprintln!(
            "[l4a-logging] cannot write to log directory {}: {err}",
            opts.dir.display()
        );
        tracing::warn!(dir = %opts.dir.display(), error = %err, "File logging unavailable; logging to console only");
    }
    tracing::info!(
        app = %opts.app_label,
        pid = std::process::id(),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        dir = %opts.dir.display(),
        "Logging initialized"
    );

    LogSession {
        dir: opts.dir,
        file_logging: file_error.is_none(),
        installed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn init_writes_dated_records_to_rolling_file() {
        let dir = tempfile::tempdir().unwrap();
        let utc_before = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let local_before = Local::now().format("%Y-%m-%d").to_string();

        let mut opts = LogOptions::new(dir.path(), "l4a-test");
        opts.app_label = "test 1.0".into();
        opts.console = ConsoleTarget::None;
        let session = init(opts);
        assert!(session.installed);
        assert!(session.file_logging);
        tracing::info!(target: "l4a::test", answer = 42, "hello log");

        let utc_after = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let local_after = Local::now().format("%Y-%m-%d").to_string();
        let path_after = dir.path().join(format!("l4a-test.{utc_after}.log"));
        let path_before = dir.path().join(format!("l4a-test.{utc_before}.log"));
        let path = if path_after.exists() {
            path_after
        } else {
            path_before
        };
        let text = fs::read_to_string(&path).unwrap();
        let record = text.lines().find(|l| l.contains("hello log")).unwrap();
        assert!(
            record.starts_with(&local_after) || record.starts_with(&local_before),
            "record lacks local date ({local_before} / {local_after}): {record}"
        );
        assert!(record.contains("l4a::test"));
        assert!(record.contains("answer=42"));
        assert!(
            !record.contains('\u{1b}'),
            "file log must not contain ANSI codes"
        );
    }
}
