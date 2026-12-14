use super::auth::AuthFlowSlot;
use super::connection::{should_retry_network, ConnectionMeta, ConnectionSlot};
use super::mapping::{build_query_files_proto, build_search_files_proto};
use super::persona::MAX_PERSONA_CACHE_ENTRIES;
use super::wire::{
    service_method_lossy, MessageSchema, GET_DETAILS_RESPONSE_SCHEMA, QUERY_FILES_RESPONSE_SCHEMA,
};
use super::{
    SteamSearchRequest, WorkshopObservation, WorkshopQueryPage, WorkshopUpstream,
    DETAILS_BATCH_SIZE,
};
use crate::config::CatalogConfigStore;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use l4a_protocol::{CatalogSteamStatus, SteamAuthFlowStatus, WorkshopId};
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use steam_vent::{Connection, ServerList, ServiceMethodRequest};
use steam_vent_proto_steam::steammessages_publishedfile_steamclient::CPublishedFile_GetDetails_Request;
use tokio::sync::{Mutex, OwnedSemaphorePermit, RwLock, Semaphore};

pub(super) struct SteamCmInner {
    pub(super) config_store: Arc<CatalogConfigStore>,
    pub(super) server_list: Mutex<Option<ServerList>>,
    pub(super) connection: Mutex<ConnectionSlot>,
    pub(super) meta: Arc<RwLock<ConnectionMeta>>,
    pub(super) auth_flow: Mutex<AuthFlowSlot>,
    pub(super) guard_file_lock: Arc<StdMutex<()>>,
    pub(super) persona_cache: moka::sync::Cache<u64, String>,
    pub(super) search_persona_gate: Arc<Semaphore>,
    pub(super) request_gate: Arc<Semaphore>,
    pub(super) total_requests: AtomicU64,
    pub(super) failed_requests: AtomicU64,
}

struct RpcSuccess<R> {
    permit: OwnedSemaphorePermit,
    conn: Connection,
    observed_at: DateTime<Utc>,
    response: R,
}

#[derive(Clone)]
pub struct SteamCmClient {
    pub(super) inner: Arc<SteamCmInner>,
}

impl SteamCmInner {
    async fn call_rpc_with_retry<Req, F>(
        &self,
        op_name: &str,
        schema: &'static MessageSchema,
        make_req: F,
    ) -> anyhow::Result<RpcSuccess<Req::Response>>
    where
        Req: ServiceMethodRequest,
        F: Fn(u32) -> Req,
    {
        let permit = self.request_gate.clone().acquire_owned().await?;
        let app_id = self.config_store.get().steam.app_id;
        let (conn_gen, mut conn) = match self.get_or_connect().await {
            Ok(pair) => pair,
            Err(err) => {
                self.record_request_failure(err.to_string()).await;
                return Err(err);
            }
        };
        self.total_requests.fetch_add(1, Ordering::Relaxed);

        // Order overlapping requests by the start of the RPC, before any enrichment or database work.
        let mut observed_at = Utc::now();
        let response = match service_method_lossy(&conn, make_req(app_id), schema).await {
            Ok(resp) => resp,
            Err(err) if should_retry_network(&err) => {
                conn = match self.invalidate_and_reconnect(Some(conn_gen)).await {
                    Ok((_, reconnected)) => reconnected,
                    Err(reconnect_err) => {
                        self.record_request_failure(reconnect_err.to_string()).await;
                        return Err(reconnect_err);
                    }
                };
                observed_at = Utc::now();
                match service_method_lossy(&conn, make_req(app_id), schema).await {
                    Ok(resp) => resp,
                    Err(retry_err) => {
                        let msg = format!("Steam CM {op_name} 重试失败: {retry_err}");
                        self.record_request_failure(msg.clone()).await;
                        return Err(anyhow::anyhow!(msg));
                    }
                }
            }
            Err(err) => {
                let msg = format!("Steam CM {op_name} 调用失败: {err}");
                self.record_request_failure(msg.clone()).await;
                return Err(anyhow::anyhow!(msg));
            }
        };

        Ok(RpcSuccess {
            permit,
            conn,
            observed_at,
            response,
        })
    }
}

fn build_query_page(
    total: Option<u32>,
    next_cursor: Option<String>,
    outcomes: Vec<WorkshopObservation>,
) -> WorkshopQueryPage {
    WorkshopQueryPage {
        total: u64::from(total.unwrap_or(0)),
        next_cursor: next_cursor
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        outcomes,
    }
}

fn log_query_result(
    purpose: &'static str,
    detail: impl Debug,
    started: std::time::Instant,
    result: &anyhow::Result<WorkshopQueryPage>,
) {
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(page) => tracing::info!(
            target: "l4a::net",
            purpose,
            ?detail,
            returned = page.outcomes.len(),
            total = page.total,
            elapsed_ms,
            "Steam CM query completed"
        ),
        Err(err) => tracing::warn!(
            target: "l4a::net",
            purpose,
            ?detail,
            elapsed_ms,
            error = %err,
            "Steam CM query failed"
        ),
    }
}

impl SteamCmClient {
    pub fn new(config_store: Arc<CatalogConfigStore>) -> Self {
        let concurrency = config_store.get().steam.request_concurrency.clamp(1, 16);
        Self {
            inner: Arc::new(SteamCmInner {
                config_store,
                server_list: Mutex::new(None),
                connection: Mutex::new(ConnectionSlot::default()),
                meta: Arc::new(RwLock::new(ConnectionMeta::default())),
                auth_flow: Mutex::new(AuthFlowSlot::default()),
                guard_file_lock: Arc::new(StdMutex::new(())),
                persona_cache: moka::sync::Cache::new(MAX_PERSONA_CACHE_ENTRIES),
                search_persona_gate: Arc::new(Semaphore::new(1)),
                request_gate: Arc::new(Semaphore::new(concurrency)),
                total_requests: AtomicU64::new(0),
                failed_requests: AtomicU64::new(0),
            }),
        }
    }

    async fn fetch_details_chunk(
        &self,
        ids: &[WorkshopId],
    ) -> anyhow::Result<Vec<WorkshopObservation>> {
        let rpc = self
            .inner
            .call_rpc_with_retry("GetDetails", GET_DETAILS_RESPONSE_SCHEMA, |app_id| {
                CPublishedFile_GetDetails_Request {
                    publishedfileids: ids.iter().map(|id| id.as_u64()).collect(),
                    includetags: Some(true),
                    includeadditionalpreviews: Some(true),
                    includechildren: Some(true),
                    includevotes: Some(true),
                    appid: Some(app_id),
                    ..Default::default()
                }
            })
            .await?;
        let mut outcomes = self
            .inner
            .map_details(
                &rpc.conn,
                &rpc.response.publishedfiledetails,
                rpc.observed_at,
            )
            .await;
        outcomes.retain(|observation| ids.contains(&observation.outcome.workshop_id()));
        Ok(outcomes)
    }
}

#[async_trait]
impl WorkshopUpstream for SteamCmClient {
    async fn fetch_details(&self, ids: &[WorkshopId]) -> anyhow::Result<Vec<WorkshopObservation>> {
        let mut all_outcomes = Vec::with_capacity(ids.len());
        let mut last_error = None;
        for ids in ids.chunks(DETAILS_BATCH_SIZE) {
            let started = std::time::Instant::now();
            match self.fetch_details_chunk(ids).await {
                Ok(outcomes) => {
                    tracing::info!(
                        target: "l4a::net",
                        purpose = "steam_cm.get_details",
                        requested = ids.len(),
                        returned = outcomes.len(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Steam CM details fetch completed"
                    );
                    all_outcomes.extend(outcomes);
                }
                Err(err) => {
                    tracing::warn!(
                        target: "l4a::net",
                        purpose = "steam_cm.get_details",
                        %err,
                        count = ids.len(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Steam CM details chunk fetch failed"
                    );
                    last_error = Some(err);
                }
            }
        }

        if !ids.is_empty() && all_outcomes.is_empty() {
            return Err(
                last_error.unwrap_or_else(|| anyhow::anyhow!("Steam CM 未核验任何请求的条目"))
            );
        }
        if !ids.is_empty() && last_error.is_none() {
            self.inner.clear_last_error().await;
        }
        Ok(all_outcomes)
    }

    async fn query_files(
        &self,
        query_type: u32,
        file_type: u32,
        cursor: &str,
        num_per_page: u32,
    ) -> anyhow::Result<WorkshopQueryPage> {
        let started = std::time::Instant::now();
        let result: anyhow::Result<WorkshopQueryPage> = async {
            let rpc = self
                .inner
                .call_rpc_with_retry("QueryFiles", QUERY_FILES_RESPONSE_SCHEMA, |app_id| {
                    build_query_files_proto(app_id, query_type, file_type, cursor, num_per_page)
                })
                .await?;
            let outcomes = self
                .inner
                .map_details(
                    &rpc.conn,
                    &rpc.response.publishedfiledetails,
                    rpc.observed_at,
                )
                .await;
            anyhow::ensure!(
                outcomes.len() == rpc.response.publishedfiledetails.len(),
                "Steam CM QueryFiles 包含未核验的条目"
            );
            self.inner.clear_last_error().await;
            Ok(build_query_page(
                rpc.response.total,
                rpc.response.next_cursor,
                outcomes,
            ))
        }
        .await;
        log_query_result(
            "steam_cm.query_files",
            (query_type, file_type, num_per_page),
            started,
            &result,
        );
        result
    }

    async fn search_files(
        &self,
        request: &SteamSearchRequest,
    ) -> anyhow::Result<WorkshopQueryPage> {
        let started = std::time::Instant::now();
        let result: anyhow::Result<WorkshopQueryPage> = async {
            let rpc = self
                .inner
                .call_rpc_with_retry("search_files", QUERY_FILES_RESPONSE_SCHEMA, |app_id| {
                    build_search_files_proto(app_id, request)
                })
                .await?;
            let outcomes = self
                .inner
                .map_cached_details(&rpc.response.publishedfiledetails, rpc.observed_at);
            if !rpc.response.publishedfiledetails.is_empty() && outcomes.is_empty() {
                let msg = "Steam CM search_files 未核验任何返回的条目".to_string();
                self.inner.record_request_failure(msg.clone()).await;
                return Err(anyhow::anyhow!(msg));
            }
            if outcomes.len() < rpc.response.publishedfiledetails.len() {
                tracing::warn!(
                    returned = rpc.response.publishedfiledetails.len(),
                    verified = outcomes.len(),
                    "Steam CM search_files: some item states could not be verified"
                );
            }
            self.inner.clear_last_error().await;
            drop(rpc.permit);
            self.inner
                .enrich_search_personas(rpc.conn, &rpc.response.publishedfiledetails);
            Ok(build_query_page(
                rpc.response.total,
                rpc.response.next_cursor,
                outcomes,
            ))
        }
        .await;
        log_query_result("steam_cm.search_files", request, started, &result);
        result
    }

    async fn status(&self) -> CatalogSteamStatus {
        self.inner.status().await
    }

    async fn reconnect(&self) -> anyhow::Result<CatalogSteamStatus> {
        self.inner.invalidate_and_reconnect(None).await?;
        Ok(self.inner.status().await)
    }

    async fn start_qr_auth(&self) -> anyhow::Result<SteamAuthFlowStatus> {
        self.start_qr_auth_impl().await
    }

    async fn start_credentials_auth(
        &self,
        account_name: String,
        password: String,
    ) -> anyhow::Result<SteamAuthFlowStatus> {
        self.start_credentials_auth_impl(account_name, password)
            .await
    }

    async fn submit_guard_code(
        &self,
        flow_id: &str,
        code: &str,
    ) -> anyhow::Result<SteamAuthFlowStatus> {
        self.submit_guard_code_impl(flow_id, code).await
    }

    async fn set_refresh_token(
        &self,
        account_name: String,
        refresh_token: String,
    ) -> anyhow::Result<CatalogSteamStatus> {
        self.set_refresh_token_impl(account_name, refresh_token)
            .await
    }

    async fn switch_anonymous(&self) -> anyhow::Result<CatalogSteamStatus> {
        self.switch_anonymous_impl().await
    }
}
