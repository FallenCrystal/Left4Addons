use clap::Parser;
use l4a_server::{build_bootstrap_router, ServerState};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Parser)]
#[command(
    name = "l4a-server",
    about = "Left4Addons v2 SteamKit CM 创意工坊缓存后端"
)]
struct Cli {
    /// TOML 配置文件路径（不存在时首次运行将自动生成默认配置与随机管理员密码）
    #[arg(short, long, default_value = "./catalog.toml")]
    config: PathBuf,

    /// 可选：覆盖配置文件中的监听地址
    #[arg(long)]
    bind: Option<String>,

    /// 可选：覆盖配置文件中的 SQLite 数据库路径
    #[arg(long)]
    db_path: Option<PathBuf>,

    /// 日志目录（默认为配置文件所在目录下的 `logs/`）。当前会话写入 `latest.log`，
    /// 启动时上一会话日志会被压缩为 `l4a-server-YYYY-MM-DD_HH-MM-SS.tar.gz`
    #[arg(long, env = "L4A_SERVER_LOG_DIR")]
    log_dir: Option<PathBuf>,

    /// 保留的历史日志归档数量（0 表示不限制）
    #[arg(long, env = "L4A_SERVER_LOG_KEEP", default_value_t = l4a_logging::DEFAULT_KEEP_ARCHIVES)]
    log_keep: usize,
}

struct RuntimeHandles {
    worker_token: CancellationToken,
    filter_service: Arc<l4a_server::filter::CatalogFilterService>,
}

fn default_log_dir(config: &Path) -> PathBuf {
    config
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("logs")
}

fn main() -> anyhow::Result<()> {
    l4a_server::init_filter_image_worker();
    serve()
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mut log_options = l4a_logging::LogOptions::new(
        cli.log_dir
            .clone()
            .unwrap_or_else(|| default_log_dir(&cli.config)),
        "l4a-server",
    );
    log_options.app_label = format!("l4a-server {}", env!("CARGO_PKG_VERSION"));
    log_options.keep_archives = cli.log_keep;
    log_options.console = l4a_logging::ConsoleTarget::Stdout;
    let _log_session = l4a_logging::init(log_options);

    let config_path = cli.config.clone();
    let db_override = cli.db_path.clone();
    let bind_override = cli.bind.clone();
    let (
        store,
        auth,
        bind_addr,
        db_path,
        pool_size,
        initial_user,
        initial_pass,
        generated_password,
    ) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let (cfg, generated_password) =
            l4a_server::config::CatalogConfig::load_or_init(&config_path)?;
        let bind_addr = bind_override.unwrap_or_else(|| cfg.server.bind.clone());
        let db_path = db_override.unwrap_or_else(|| cfg.server.db_path.clone());
        let pool_size = cfg.server.db_read_pool_size;
        let initial_user = cfg.admin.username.clone();
        let initial_pass = cfg.admin.password.clone();
        let session_ttl_hours = cfg.admin.session_ttl_hours;
        let store = Arc::new(l4a_server::config::CatalogConfigStore::new(
            Some(config_path),
            cfg,
        ));
        let auth = Arc::new(l4a_server::auth::AdminAuthManager::new(
            initial_user.clone(),
            initial_pass.clone(),
            session_ttl_hours,
        ));
        Ok((
            store,
            auth,
            bind_addr,
            db_path,
            pool_size,
            initial_user,
            initial_pass,
            generated_password,
        ))
    })
    .await??;

    if generated_password {
        // The plaintext password goes to the console only, never into the persistent log files.
        println!(
            "已生成并保存初始管理员密码，请使用以下账号密码登录控制台: username={initial_user} password={initial_pass} (config={})",
            cli.config.display()
        );
        tracing::info!(
            config = %cli.config.display(),
            username = %initial_user,
            "Generated and saved initial admin password (plaintext printed to console only; also available in config [admin].password)"
        );
    }

    let listener = TcpListener::bind(&bind_addr).await?;
    let (app, bootstrap_handle) = build_bootstrap_router(
        store.clone(),
        auth.clone(),
        "正在打开本地 SQLite 缓存数据库…",
    );
    tracing::info!(
        bind = %bind_addr,
        config = %cli.config.display(),
        db = %db_path.display(),
        console = %format!("http://{bind_addr}/admin/"),
        "l4a-server HTTP listener started; opening catalog database in background"
    );

    let shutdown_token = CancellationToken::new();
    {
        let signal_shutdown = shutdown_token.clone();
        let signal_progress = bootstrap_handle.progress().clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            signal_progress.abort();
            signal_shutdown.cancel();
        });
    }

    let init_task = {
        let store = store.clone();
        let auth = auth.clone();
        let bootstrap = bootstrap_handle.clone();
        let shutdown = shutdown_token.clone();
        let config_display = cli.config.clone();
        let db_path_for_open = db_path.clone();
        let bind_for_log = bind_addr.clone();
        tokio::spawn(async move {
            let progress = bootstrap.progress().clone();
            let db_for_blocking = db_path_for_open.clone();
            let config_for_blocking = config_display.clone();
            let open_res = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                tracing::info!(
                    config = %config_for_blocking.display(),
                    db = %db_for_blocking.display(),
                    read_pool_size = pool_size,
                    "Opening catalog database"
                );
                let repo = Arc::new(
                    l4a_server::db::ServerRepo::open_with_pool_size_and_progress(
                        &db_for_blocking,
                        pool_size,
                        Some(&progress),
                    )?,
                );
                if !progress.is_aborted() {
                    progress.set("正在预热目录统计缓存…");
                    let _ = repo.stats();
                }
                Ok(repo)
            })
            .await
            .map_err(|join_err| anyhow::anyhow!("数据库初始化线程异常终止: {join_err}"));

            let repo = match open_res {
                Ok(Ok(repo)) => repo,
                Ok(Err(err)) => {
                    if shutdown.is_cancelled() || bootstrap.progress().is_aborted() {
                        tracing::info!(
                            "Catalog database startup migration aborted due to shutdown"
                        );
                        return Ok(None);
                    }
                    tracing::error!(error = %err, "Failed to open or migrate catalog database");
                    shutdown.cancel();
                    return Err(err);
                }
                Err(err) => {
                    tracing::error!(error = %err, "Catalog database startup worker panicked");
                    shutdown.cancel();
                    return Err(err);
                }
            };

            if shutdown.is_cancelled() || bootstrap.progress().is_aborted() {
                return Ok(None);
            }

            let upstream: Arc<dyn l4a_server::upstream::WorkshopUpstream> =
                Arc::new(l4a_server::upstream::SteamCmClient::new(store.clone()));
            let state = ServerState::with_components_and_auth(store, repo, auth, upstream);
            if shutdown.is_cancelled() {
                state.filter.shutdown().await;
                return Ok(None);
            }
            let worker_token = state.sync.spawn_background_workers();
            let filter_service = state.filter.clone();
            bootstrap.mark_ready(state);
            tracing::info!(
                bind = %bind_for_log,
                db = %db_path_for_open.display(),
                "l4a-server (SteamKit CM Catalog) database ready"
            );
            Ok::<_, anyhow::Error>(Some(RuntimeHandles {
                worker_token,
                filter_service,
            }))
        })
    };

    let shutdown_for_serve = shutdown_token.clone();
    let serve_result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_for_serve.cancelled().await;
    })
    .await;

    bootstrap_handle.progress().abort();
    shutdown_token.cancel();

    let init_outcome = init_task
        .await
        .map_err(|join_err| anyhow::anyhow!("后台初始化任务异常终止: {join_err}"))?;
    let init_err = match init_outcome {
        Ok(Some(runtime)) => {
            runtime.worker_token.cancel();
            runtime.filter_service.shutdown().await;
            None
        }
        Ok(None) => None,
        Err(err) => Some(err),
    };

    if let Some(err) = init_err {
        return Err(err);
    }
    if let Err(err) = &serve_result {
        tracing::error!(error = %err, "l4a-server exited with error");
    } else {
        tracing::info!("l4a-server stopped");
    }
    serve_result?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "Failed to register Ctrl+C signal handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(err) => {
                tracing::error!(error = %err, "Failed to register SIGTERM signal handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    tracing::info!("Shutdown signal received; gracefully stopping l4a-server and managed filter child process...");
}
