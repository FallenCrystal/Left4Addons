use super::auth::{ActiveFlowHandle, AuthenticatedSession};
use super::cm_client::{SteamCmClient, SteamCmInner};
use super::AUTH_FLOW_TIMEOUT;
use chrono::Utc;
use l4a_protocol::{SteamAuthFlowKind, SteamAuthFlowState, SteamAuthFlowStatus};
use qrcode::{render::svg, QrCode};
use std::sync::Arc;
use std::time::Duration;
use steam_vent::{Connection, ConnectionTrait, ServerList};
use steam_vent_proto_common::protobuf::{EnumOrUnknown, MessageField};
use steam_vent_proto_steam::steammessages_auth_steamclient::{
    CAuthentication_BeginAuthSessionViaQR_Request, CAuthentication_BeginAuthSessionViaQR_Response,
    CAuthentication_DeviceDetails, CAuthentication_PollAuthSessionStatus_Request,
    EAuthTokenPlatformType,
};
use tokio::sync::oneshot;

pub fn render_qr_svg(url: &str) -> Option<String> {
    let code = QrCode::new(url.as_bytes()).ok()?;
    Some(
        code.render::<svg::Color<'_>>()
            .min_dimensions(200, 200)
            .dark_color(svg::Color("#111815"))
            .light_color(svg::Color("#ffffff"))
            .build(),
    )
}

impl SteamCmInner {
    async fn create_qr_session(
        &self,
    ) -> anyhow::Result<(
        ServerList,
        Connection,
        CAuthentication_BeginAuthSessionViaQR_Response,
    )> {
        let server_list = self.ensure_server_list().await?;
        let mut anon_conn = Connection::anonymous(&server_list)
            .await
            .map_err(|e| anyhow::anyhow!("创建 QR 认证会话失败: {e}"))?;
        anon_conn.set_timeout(Duration::from_secs(20));

        let qr_req = CAuthentication_BeginAuthSessionViaQR_Request {
            device_friendly_name: Some("Left4Addons Catalog Server".to_string()),
            platform_type: Some(EnumOrUnknown::new(
                EAuthTokenPlatformType::k_EAuthTokenPlatformType_SteamClient,
            )),
            device_details: MessageField::some(CAuthentication_DeviceDetails {
                device_friendly_name: Some("Left4Addons Catalog Server".to_string()),
                platform_type: Some(EnumOrUnknown::new(
                    EAuthTokenPlatformType::k_EAuthTokenPlatformType_SteamClient,
                )),
                os_type: Some(1),
                ..Default::default()
            }),
            website_id: Some("Client".to_string()),
            ..Default::default()
        };

        let started = anon_conn
            .service_method(qr_req)
            .await
            .map_err(|e| anyhow::anyhow!("发起 Steam QR 登录请求失败: {e}"))?;
        Ok((server_list, anon_conn, started))
    }

    async fn run_qr_flow(
        self: &Arc<Self>,
        generation: u64,
        ready: oneshot::Sender<anyhow::Result<SteamAuthFlowStatus>>,
    ) {
        let (server_list, connection, started) = match self.create_qr_session().await {
            Ok(session) => session,
            Err(err) => {
                self.fail_flow(generation, err.to_string()).await;
                let _ = ready.send(Err(err));
                return;
            }
        };
        let status = self
            .set_qr_challenge(generation, started.challenge_url())
            .await;
        let registered = status.is_ok();
        let _ = ready.send(status);
        if !registered {
            return;
        }

        let poll = async {
            let mut client_id = started.client_id();
            let request_id = started.request_id().to_vec();
            let poll_interval = Duration::from_secs_f32(started.interval().clamp(1.5, 5.0));
            loop {
                tokio::time::sleep(poll_interval).await;
                let response = connection
                    .service_method(CAuthentication_PollAuthSessionStatus_Request {
                        client_id: Some(client_id),
                        request_id: Some(request_id.clone()),
                        ..Default::default()
                    })
                    .await
                    .map_err(|err| anyhow::anyhow!("轮询扫码状态失败: {err}"))?;
                if response.has_new_client_id() {
                    client_id = response.new_client_id();
                }
                if response.has_new_challenge_url() {
                    self.set_qr_challenge(generation, response.new_challenge_url())
                        .await?;
                }
                if response.has_refresh_token() && response.has_account_name() {
                    let account = response.account_name().to_string();
                    let token = response.refresh_token().to_string();
                    let conn = Connection::access(&server_list, &account, &token)
                        .await
                        .map_err(|err| anyhow::anyhow!("使用扫码 Token 建立会话失败: {err}"))?;
                    return Ok(AuthenticatedSession {
                        conn,
                        account_name: account,
                        refresh_token: token,
                    });
                }
            }
        };
        let session = tokio::time::timeout(AUTH_FLOW_TIMEOUT, poll)
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("二维码已超时过期，请重新生成")));
        self.finish_auth_flow(generation, session).await;
    }

    pub(super) async fn set_qr_challenge(
        &self,
        generation: u64,
        challenge_url: &str,
    ) -> anyhow::Result<SteamAuthFlowStatus> {
        let mut slot = self.auth_flow.lock().await;
        slot.ensure_current(generation)?;
        let flow = slot
            .active
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Steam 扫码流程已结束"))?;
        flow.status.state = SteamAuthFlowState::WaitingForScan;
        flow.status.challenge_url = Some(challenge_url.to_string());
        flow.status.qr_svg = render_qr_svg(challenge_url);
        flow.status.updated_at = Utc::now();
        Ok(flow.status.clone())
    }
}

impl SteamCmClient {
    pub(super) async fn start_qr_auth_impl(&self) -> anyhow::Result<SteamAuthFlowStatus> {
        let initial_status = SteamAuthFlowStatus {
            flow_id: format!("qr_{}", uuid::Uuid::new_v4().simple()),
            kind: SteamAuthFlowKind::Qr,
            state: SteamAuthFlowState::Authenticating,
            challenge_url: None,
            qr_svg: None,
            code_prompt: None,
            account_name: None,
            error: None,
            updated_at: Utc::now(),
        };
        let (ready, started) = oneshot::channel();
        {
            let mut slot = self.inner.auth_flow.lock().await;
            let generation = slot.begin();
            let inner = Arc::clone(&self.inner);
            let join = tokio::spawn(async move {
                inner.run_qr_flow(generation, ready).await;
            });
            slot.active = Some(ActiveFlowHandle {
                status: initial_status,
                abort_handle: Some(join.abort_handle()),
                code_writer: None,
            });
        }
        started
            .await
            .map_err(|_| anyhow::anyhow!("Steam 扫码流程已被替换"))?
    }
}
