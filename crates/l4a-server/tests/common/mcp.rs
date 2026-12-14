use axum::{
    extract::{ConnectInfo, Request},
    http::{header, StatusCode},
    middleware::{self, Next},
};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::MockWorkshopUpstream,
    ServerState,
};
use reqwest::{Client, Response};
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::{net::TcpListener, task::JoinHandle};

pub const ORIGIN: &str = "https://catalog.example.test:8443";
pub const RESOURCE: &str = "https://catalog.example.test:8443/mcp";
pub const REDIRECT: &str = "http://127.0.0.1:51687/callback";
pub const VERIFIER: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
pub const FIXTURE_ADMIN: &str = "fixture-admin-password";

pub struct McpFixture {
    pub client: Client,
    pub base: String,
    task: JoinHandle<()>,
    pub peers: Arc<Mutex<Vec<SocketAddr>>>,
    pub upstream: Arc<MockWorkshopUpstream>,
}

impl Drop for McpFixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl McpFixture {
    pub async fn start(enabled: bool, default_source: &str, allow_images: bool) -> Self {
        let config: CatalogConfig = toml::from_str(&format!(
            r#"
            [admin]
            password = "{FIXTURE_ADMIN}"
            [search]
            default_source = "{default_source}"
            [mcp]
            enabled = {enabled}
            origin = "{ORIGIN}"
            allow_images = {allow_images}
            max_results = 1
            max_page = 20
        "#
        ))
        .unwrap();
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let record = serde_json::from_value(json!({
            "workshopId":"5123456","title":"Catalog fixture","status":"active","source":"steam_kit",
            "previewUrl":"https://invalid.example/private","fileUrl":"https://invalid.example/file",
            "fetchedAt":"2026-01-01T00:00:00Z"
        }))
        .unwrap();
        repo.upsert_item(&record, false, true).unwrap();
        let state = ServerState::with_components(
            Arc::new(CatalogConfigStore::new(None, config)),
            repo,
            upstream.clone(),
        );
        Self::start_with_state(state, upstream).await
    }

    pub async fn start_with_state(state: ServerState, upstream: Arc<MockWorkshopUpstream>) -> Self {
        let peers = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&peers);
        let router = build_router(state).layer(middleware::from_fn(
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request, next: Next| {
                let observed = Arc::clone(&observed);
                async move {
                    observed.lock().unwrap().push(peer);
                    next.run(request).await
                }
            },
        ));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        Self {
            client,
            base,
            task,
            peers,
            upstream,
        }
    }

    pub async fn rpc(
        &self,
        token: Option<&str>,
        method: &str,
        params: Value,
        modern: bool,
    ) -> Response {
        let mut request = self
            .client
            .post(format!("{}/mcp", self.base))
            .header(header::HOST, "catalog.example.test:8443")
            .header(header::ACCEPT, "application/json, text/event-stream");
        let mut params = params;
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientInfo": {"name":"fixture","version":"1"},
                "io.modelcontextprotocol/clientCapabilities": {}
            });
            request = request
                .header("MCP-Protocol-Version", "2026-07-28")
                .header("Mcp-Method", method);
            if let Some(name) = params["name"].as_str() {
                request = request.header("Mcp-Name", name);
            }
        }
        request
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .unwrap()
    }

    pub async fn tool(&self, token: Option<&str>, name: &str, args: Value) -> Value {
        let response = self
            .rpc(
                token,
                "tools/call",
                json!({"name":name,"arguments":args}),
                true,
            )
            .await;
        let status = response.status();
        let body = response.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_str(&body).unwrap()
    }
}

pub async fn admin_mcp_status(client: &Client, base: &str, admin: &str) -> Value {
    client
        .get(format!("{base}/api/v1/admin/mcp/status"))
        .header("x-admin-token", admin)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

pub async fn patch_current_mcp(
    client: &Client,
    base: &str,
    admin: &str,
) -> reqwest::RequestBuilder {
    let status = admin_mcp_status(client, base, admin).await;
    client
        .patch(format!("{base}/api/v1/admin/config/mcp"))
        .header("x-admin-token", admin)
        .header(header::IF_MATCH, status["configRevision"].as_str().unwrap())
}

pub fn tiny_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = Vec::new();
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .unwrap();
    buf
}
