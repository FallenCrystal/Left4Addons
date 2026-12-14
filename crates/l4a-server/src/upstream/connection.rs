use super::cm_client::SteamCmInner;
use chrono::{DateTime, Utc};
use l4a_protocol::{CatalogSteamStatus, SteamAuthMode, SteamConnectionState};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use steam_vent::{Connection, NetworkError, ServerList};
use tokio::sync::RwLock;

#[derive(Default)]
pub(super) struct ConnectionSlot {
    pub(super) generation: u64,
    pub(super) conn: Option<Connection>,
}

#[derive(Default)]
pub(super) struct ConnectionMeta {
    state: SteamConnectionState,
    steam_id: Option<String>,
    cell_id: Option<u32>,
    country_code: Option<String>,
    connected_since: Option<DateTime<Utc>>,
    last_error: Option<String>,
}

struct ConnectStateGuard {
    meta: Arc<RwLock<ConnectionMeta>>,
    completed: bool,
}

impl ConnectStateGuard {
    fn new(meta: Arc<RwLock<ConnectionMeta>>) -> Self {
        Self {
            meta,
            completed: false,
        }
    }

    fn disarm(&mut self) {
        self.completed = true;
    }
}

impl Drop for ConnectStateGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        if let Ok(mut meta) = self.meta.try_write() {
            if matches!(
                meta.state,
                SteamConnectionState::Connecting | SteamConnectionState::Reconnecting
            ) {
                meta.state = SteamConnectionState::Disconnected;
            }
        } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let meta = Arc::clone(&self.meta);
            handle.spawn(async move {
                let mut m = meta.write().await;
                if matches!(
                    m.state,
                    SteamConnectionState::Connecting | SteamConnectionState::Reconnecting
                ) {
                    m.state = SteamConnectionState::Disconnected;
                }
            });
        }
    }
}

pub(super) fn should_retry_network(err: &NetworkError) -> bool {
    matches!(
        err,
        NetworkError::IO(_)
            | NetworkError::Ws(_)
            | NetworkError::CryptoHandshakeFailed
            | NetworkError::CryptoError(_)
            | NetworkError::EOF
            | NetworkError::Timeout
    )
}

impl SteamCmInner {
    pub(super) async fn ensure_server_list(&self) -> anyhow::Result<ServerList> {
        let mut guard = self.server_list.lock().await;
        if let Some(ref list) = *guard {
            return Ok(list.clone());
        }
        let discovered = ServerList::discover()
            .await
            .map_err(|e| anyhow::anyhow!("发现 Steam CM 节点列表失败: {e}"))?;
        *guard = Some(discovered.clone());
        Ok(discovered)
    }

    async fn connect_fresh(&self, reconnecting: bool) -> anyhow::Result<Connection> {
        let connect_started = std::time::Instant::now();
        let mut state_guard = ConnectStateGuard::new(Arc::clone(&self.meta));
        {
            let mut m = self.meta.write().await;
            m.state = if reconnecting {
                SteamConnectionState::Reconnecting
            } else {
                SteamConnectionState::Connecting
            };
        }
        let server_list = match self.ensure_server_list().await {
            Ok(s) => s,
            Err(err) => {
                let mut m = self.meta.write().await;
                m.state = SteamConnectionState::Error;
                m.last_error = Some(err.to_string());
                state_guard.disarm();
                return Err(err);
            }
        };

        let steam_cfg = self.config_store.get().steam;
        let conn_res = match (
            steam_cfg.mode,
            steam_cfg.account_name.as_deref(),
            steam_cfg.refresh_token.as_deref(),
        ) {
            (SteamAuthMode::Account, Some(acc), Some(tok))
                if !acc.trim().is_empty() && !tok.trim().is_empty() =>
            {
                Connection::access(&server_list, acc.trim(), tok.trim())
                    .await
                    .map_err(|e| anyhow::anyhow!("使用 Refresh Token 登录 Steam CM 失败: {e}"))
            }
            _ => Connection::anonymous(&server_list)
                .await
                .map_err(|e| anyhow::anyhow!("建立匿名 Steam CM 会话失败: {e}")),
        };

        match conn_res {
            Ok(mut conn) => {
                tracing::info!(
                    target: "l4a::net",
                    purpose = "steam_cm.connect",
                    mode = ?steam_cfg.mode,
                    reconnecting,
                    elapsed_ms = connect_started.elapsed().as_millis() as u64,
                    "Steam CM session established"
                );
                conn.set_timeout(Duration::from_secs(20));
                self.record_connected(&conn).await;
                state_guard.disarm();
                Ok(conn)
            }
            Err(err) => {
                tracing::warn!(
                    target: "l4a::net",
                    purpose = "steam_cm.connect",
                    mode = ?steam_cfg.mode,
                    reconnecting,
                    elapsed_ms = connect_started.elapsed().as_millis() as u64,
                    error = %err,
                    "Failed to establish Steam CM session"
                );
                let mut m = self.meta.write().await;
                m.state = SteamConnectionState::Error;
                m.last_error = Some(err.to_string());
                state_guard.disarm();
                Err(err)
            }
        }
    }

    async fn record_connected(&self, conn: &Connection) {
        Self::set_connected_meta(&mut *self.meta.write().await, conn);
    }

    pub(super) fn set_connected_meta(m: &mut ConnectionMeta, conn: &Connection) {
        m.state = SteamConnectionState::Connected;
        m.steam_id = Some(u64::from(conn.steam_id()).to_string());
        m.cell_id = Some(conn.cell_id());
        m.country_code = conn.ip_country_code();
        m.connected_since = Some(Utc::now());
        m.last_error = None;
    }

    pub(super) async fn get_or_connect(&self) -> anyhow::Result<(u64, Connection)> {
        let mut guard = self.connection.lock().await;
        if let Some(ref conn) = guard.conn {
            return Ok((guard.generation, conn.clone()));
        }
        let fresh = self.connect_fresh(false).await?;
        guard.generation += 1;
        guard.conn = Some(fresh.clone());
        Ok((guard.generation, fresh))
    }

    pub(super) async fn invalidate_and_reconnect(
        &self,
        failed_gen: Option<u64>,
    ) -> anyhow::Result<(u64, Connection)> {
        let mut guard = self.connection.lock().await;
        if let (Some(failed), Some(ref conn)) = (failed_gen, &guard.conn) {
            if guard.generation != failed {
                return Ok((guard.generation, conn.clone()));
            }
        }
        guard.conn = None;
        let fresh = self.connect_fresh(true).await?;
        guard.generation += 1;
        guard.conn = Some(fresh.clone());
        Ok((guard.generation, fresh))
    }

    pub(super) async fn record_request_failure(&self, err_msg: String) {
        self.failed_requests.fetch_add(1, Ordering::Relaxed);
        self.meta.write().await.last_error = Some(err_msg);
    }

    pub(super) async fn clear_last_error(&self) {
        let mut meta = self.meta.write().await;
        if meta.state == SteamConnectionState::Connected {
            meta.last_error = None;
        }
    }

    pub(super) async fn status(&self) -> CatalogSteamStatus {
        let slot = self.auth_flow.lock().await;
        let cfg = self.config_store.get().steam;
        let m = self.meta.read().await;
        let flow = slot.active.as_ref().map(|flow| flow.status.clone());

        CatalogSteamStatus {
            provider_name: "steam-vent (SteamKit CM)".to_string(),
            mode: cfg.mode,
            connection_state: m.state,
            steam_id: m.steam_id.clone(),
            account_name: cfg.account_name,
            cell_id: m.cell_id,
            country_code: m.country_code.clone(),
            connected_since: m.connected_since,
            total_requests: self.total_requests.load(Ordering::Relaxed),
            failed_requests: self.failed_requests.load(Ordering::Relaxed),
            last_error: m.last_error.clone(),
            active_auth_flow: flow,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upstream::wire::{decode_response_lossy, QUERY_FILES_RESPONSE_SCHEMA};
    use steam_vent::EResult;
    use steam_vent_proto_steam::steammessages_publishedfile_steamclient::CPublishedFile_QueryFiles_Response;

    #[test]
    fn classifies_transport_and_protocol_failures_for_retry() {
        assert!(should_retry_network(&NetworkError::Timeout));
        assert!(should_retry_network(&NetworkError::EOF));
        assert!(!should_retry_network(&NetworkError::ApiError(
            EResult::Timeout
        )));
        let malformed = decode_response_lossy::<CPublishedFile_QueryFiles_Response>(
            "PublishedFile.QueryFiles#1",
            &[0x08, 0x80],
            QUERY_FILES_RESPONSE_SCHEMA,
        )
        .unwrap_err();
        assert!(matches!(malformed, NetworkError::MalformedBody(_)));
        assert!(!should_retry_network(&malformed));
    }
}
