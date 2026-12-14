use axum::{
    extract::{ConnectInfo, Request},
    http::{header, StatusCode},
    middleware::{self, Next},
};
use l4a_protocol::WorkshopItemRecord;
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, SteamSearchRequest, WorkshopObservation, WorkshopQueryPage,
        MATCHING_FILE_TYPE_ITEMS,
    },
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
            "[admin]\npassword = \"{FIXTURE_ADMIN}\"\n[search]\ndefault_source = \"{default_source}\"\n[mcp]\nenabled = {enabled}\norigin = \"{ORIGIN}\"\nallow_images = {allow_images}\nmax_results = 1\nmax_page = 20\n"
        ))
        .unwrap();
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let record = mcp_record(json!({
            "workshopId":"5123456","title":"Catalog fixture","status":"active","source":"steam_kit",
            "previewUrl":"https://invalid.example/private","fileUrl":"https://invalid.example/file",
            "fetchedAt":"2026-01-01T00:00:00Z"
        }));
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

    pub async fn post_mcp(&self, host: &str, origin: Option<&str>, body: &Value) -> Response {
        let mut req = self
            .client
            .post(format!("{}/mcp", self.base))
            .header(header::HOST, host)
            .header(header::ACCEPT, "application/json, text/event-stream");
        if let Some(origin) = origin {
            req = req.header(header::ORIGIN, origin);
        }
        req.json(body).send().await.unwrap()
    }

    pub async fn rpc(
        &self,
        token: Option<&str>,
        method: &str,
        mut params: Value,
        modern: bool,
    ) -> Response {
        let mut req = self
            .client
            .post(format!("{}/mcp", self.base))
            .header(header::HOST, "catalog.example.test:8443")
            .header(header::ACCEPT, "application/json, text/event-stream");
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        if modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientInfo": {"name":"fixture","version":"1"},
                "io.modelcontextprotocol/clientCapabilities": {}
            });
            req = req
                .header("MCP-Protocol-Version", "2026-07-28")
                .header("Mcp-Method", method);
            if let Some(name) = params["name"].as_str() {
                req = req.header("Mcp-Name", name);
            }
        }
        req.json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .unwrap()
    }

    pub async fn rpc_ok(
        &self,
        token: Option<&str>,
        method: &str,
        params: Value,
        modern: bool,
    ) -> Value {
        let resp = self.rpc(token, method, params, modern).await;
        assert_eq!(resp.status(), StatusCode::OK, "{method}");
        resp.json().await.unwrap()
    }

    pub async fn tool(&self, token: Option<&str>, name: &str, args: Value) -> Value {
        let resp = self
            .rpc(
                token,
                "tools/call",
                json!({"name":name,"arguments":args}),
                true,
            )
            .await;
        let status = resp.status();
        let body = resp.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    pub async fn tool_sc(&self, token: Option<&str>, name: &str, args: Value) -> Value {
        self.tool(token, name, args).await["result"]["structuredContent"].clone()
    }

    pub async fn search_sc(&self, args: Value) -> Value {
        self.tool_sc(None, "catalog_search", args).await
    }

    pub async fn item_sc(&self, args: Value) -> Value {
        self.tool_sc(None, "catalog_get_item", args).await
    }

    pub async fn img_sc(&self, args: Value) -> Value {
        self.tool_sc(None, "catalog_get_image", args).await
    }

    pub async fn patch_mcp_ok(&self, admin: &str, body: Value) -> Value {
        let resp = patch_current_mcp(&self.client, &self.base, admin)
            .await
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        resp.json().await.unwrap()
    }

    pub fn insert_search(
        &self,
        qt: u32,
        page: u32,
        q: &str,
        days: Option<u32>,
        total: u64,
        outcomes: Vec<WorkshopObservation>,
    ) {
        self.upstream.insert_search_page(
            SteamSearchRequest {
                query_type: qt,
                file_type: MATCHING_FILE_TYPE_ITEMS,
                page,
                num_per_page: 1,
                search_text: Some(q.to_owned()),
                required_tags: vec![],
                language: 0,
                days,
                search_text_target: None,
            },
            WorkshopQueryPage {
                total,
                next_cursor: None,
                outcomes,
            },
        );
    }
}

pub fn mcp_record(val: Value) -> WorkshopItemRecord {
    serde_json::from_value(val).unwrap()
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
    image::RgbaImage::from_pixel(width, height, image::Rgba(rgba))
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .unwrap();
    buf
}
