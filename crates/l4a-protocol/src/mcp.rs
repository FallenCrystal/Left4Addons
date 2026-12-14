use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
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
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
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
    #[serde(default)]
    pub allow_images: bool,
    #[serde(default = "default_max_results")]
    pub max_results: u32,
    #[serde(default = "default_max_page")]
    pub max_page: u32,
    #[serde(default = "default_image_max_bytes")]
    pub image_max_bytes: usize,
}

fn default_max_results() -> u32 {
    20
}

fn default_max_page() -> u32 {
    20
}

fn default_image_max_bytes() -> usize {
    2 * 1024 * 1024
}

impl Default for CatalogMcpConfigDto {
    fn default() -> Self {
        Self {
            enabled: false,
            origin: None,
            server_name: None,
            instructions: None,
            tool_descriptions: CatalogMcpToolDescriptionsDto::default(),
            allow_images: false,
            max_results: default_max_results(),
            max_page: default_max_page(),
            image_max_bytes: default_image_max_bytes(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct CatalogMcpStatus {
    pub config: CatalogMcpConfigDto,
    #[serde(default)]
    pub config_revision: String,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<String>", optional))]
    pub default_instructions: String,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<CatalogMcpToolDescriptionsDto>", optional))]
    pub default_tool_descriptions: CatalogMcpToolDescriptionsDto,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}
