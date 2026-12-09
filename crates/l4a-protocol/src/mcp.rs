use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpQuotaDto {
    pub window_secs: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpPublicConfigDto {
    pub enabled: bool,
    pub allow_hybrid: bool,
    pub max_results: u32,
    pub max_page: u32,
    pub quotas: Vec<CatalogMcpQuotaDto>,
}

impl Default for CatalogMcpPublicConfigDto {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_hybrid: false,
            max_results: 10,
            max_page: 20,
            quotas: vec![
                CatalogMcpQuotaDto {
                    window_secs: 60,
                    limit: 10,
                },
                CatalogMcpQuotaDto {
                    window_secs: 300,
                    limit: 30,
                },
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpClientDto {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub redirect_uris: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpTokenDto {
    pub id: String,
    pub token_sha256_prefix: String,
    pub policy_revision: String,
    pub allow_hybrid: bool,
    pub allow_images: bool,
    #[serde(default)]
    pub allow_direct_bearer: bool,
    pub max_results: u32,
    pub max_page: u32,
    pub quotas: Vec<CatalogMcpQuotaDto>,
    #[serde(default)]
    pub active_grants: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpDynamicClientDto {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub active_grants: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpDynamicClientPage {
    pub clients: Vec<CatalogMcpDynamicClientDto>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpToolDescriptionsDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_search: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_get_item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_get_image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpConfigDto {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default)]
    pub tool_descriptions: CatalogMcpToolDescriptionsDto,
    #[serde(default = "default_true")]
    pub allow_dynamic_client_registration: bool,
    #[serde(default)]
    pub trusted_proxy_ips: Vec<String>,
    pub image_max_bytes: usize,
    #[serde(default)]
    pub public: CatalogMcpPublicConfigDto,
    #[serde(default)]
    pub clients: Vec<CatalogMcpClientDto>,
}

fn default_true() -> bool {
    true
}

impl Default for CatalogMcpConfigDto {
    fn default() -> Self {
        Self {
            enabled: false,
            origin: None,
            server_name: None,
            instructions: None,
            tool_descriptions: CatalogMcpToolDescriptionsDto::default(),
            allow_dynamic_client_registration: true,
            trusted_proxy_ips: Vec::new(),
            image_max_bytes: 2 * 1024 * 1024,
            public: CatalogMcpPublicConfigDto::default(),
            clients: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpStatus {
    pub config: CatalogMcpConfigDto,
    #[serde(default)]
    pub config_revision: String,
    #[serde(default)]
    pub default_instructions: String,
    #[serde(default)]
    pub default_tool_descriptions: CatalogMcpToolDescriptionsDto,
    #[serde(default)]
    pub tokens: Vec<CatalogMcpTokenDto>,
    #[serde(default)]
    pub dynamic_client_count: usize,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default)]
    pub active_public_grants: usize,
    #[serde(default)]
    pub active_dedicated_grants: usize,
    #[serde(default)]
    pub pending_authorizations: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminCreateMcpTokenRequest {
    pub id: String,
    #[serde(default)]
    pub allow_hybrid: bool,
    #[serde(default)]
    pub allow_images: bool,
    #[serde(default)]
    pub allow_direct_bearer: bool,
    #[serde(default)]
    pub max_results: Option<u32>,
    #[serde(default)]
    pub max_page: Option<u32>,
    #[serde(default)]
    pub quotas: Option<Vec<CatalogMcpQuotaDto>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUpdateMcpTokenRequest {
    #[serde(default)]
    pub allow_hybrid: bool,
    #[serde(default)]
    pub allow_images: bool,
    #[serde(default)]
    pub allow_direct_bearer: bool,
    pub max_results: u32,
    pub max_page: u32,
    pub quotas: Vec<CatalogMcpQuotaDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminMcpTokenIssuedResponse {
    pub token_id: String,
    pub plaintext_token: String,
    pub status: CatalogMcpStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminRevokeMcpSessionsRequest {
    #[serde(default)]
    pub revoke_dynamic_clients: bool,
}
