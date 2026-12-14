mod ffi;
mod parse;
#[cfg(test)]
mod tests;

pub use parse::parse_sdk_item_value;

use async_trait::async_trait;
use chrono::Utc;
use ffi::{default_hooks_dir, DynamicBridgeState};
use l4a_protocol::{
    MetadataSource, WorkshopCollectionRecord, WorkshopFetchOutcome, WorkshopId, WorkshopItemRecord,
    WorkshopItemStatus,
};
use parse::sdk_value_is_foreign_app;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("Steamworks SDK 未启用或不可用: {0}")]
    Unavailable(String),
    #[error("调用 Steamworks bridge 失败: {0}")]
    CallFailed(String),
    #[error("解析 Steamworks 响应失败: {0}")]
    Serialization(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SteamCapabilities {
    pub bridge_available: bool,
    pub bridge_initialized: bool,
    pub bridge_version: Option<String>,
    pub current_user_steam_id: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubscribedItemInfo {
    pub workshop_id: WorkshopId,
    pub item_state: Vec<String>,
    pub install_folder: Option<String>,
    pub size_on_disk: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeDownloadStatus {
    pub subscribed: bool,
    pub installed: bool,
    pub downloaded: Option<u64>,
    pub total: Option<u64>,
    pub install_folder: Option<String>,
    pub item_state: Vec<String>,
}

#[async_trait]
pub trait SteamBridge: Send + Sync {
    async fn capabilities(&self) -> SteamCapabilities;
    async fn fetch_items(
        &self,
        ids: &[WorkshopId],
    ) -> Result<Vec<WorkshopFetchOutcome>, BridgeError>;
    async fn fetch_collection(
        &self,
        collection_id: WorkshopId,
    ) -> Result<WorkshopCollectionRecord, BridgeError>;
    async fn subscribed_items(&self) -> Result<Vec<SubscribedItemInfo>, BridgeError>;
    async fn request_download(&self, id: WorkshopId) -> Result<(), BridgeError>;
    async fn download_status(&self, id: WorkshopId) -> Result<BridgeDownloadStatus, BridgeError>;
    async fn shutdown(&self);
}

#[derive(Debug, Default)]
pub struct NullSteamBridge {
    reason: String,
}

impl NullSteamBridge {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

#[async_trait]
impl SteamBridge for NullSteamBridge {
    async fn capabilities(&self) -> SteamCapabilities {
        SteamCapabilities {
            bridge_available: false,
            bridge_initialized: false,
            bridge_version: None,
            current_user_steam_id: None,
            last_error: Some(self.reason.clone()),
        }
    }

    async fn fetch_items(
        &self,
        _ids: &[WorkshopId],
    ) -> Result<Vec<WorkshopFetchOutcome>, BridgeError> {
        Err(BridgeError::Unavailable(self.reason.clone()))
    }

    async fn fetch_collection(
        &self,
        _collection_id: WorkshopId,
    ) -> Result<WorkshopCollectionRecord, BridgeError> {
        Err(BridgeError::Unavailable(self.reason.clone()))
    }

    async fn subscribed_items(&self) -> Result<Vec<SubscribedItemInfo>, BridgeError> {
        Err(BridgeError::Unavailable(self.reason.clone()))
    }

    async fn request_download(&self, _id: WorkshopId) -> Result<(), BridgeError> {
        Err(BridgeError::Unavailable(self.reason.clone()))
    }

    async fn download_status(&self, _id: WorkshopId) -> Result<BridgeDownloadStatus, BridgeError> {
        Err(BridgeError::Unavailable(self.reason.clone()))
    }

    async fn shutdown(&self) {}
}

/// 按需加载 `l4a-steam-bridge` 动态库并隔离 FFI 调用 (支持显式 `shutdown` 以规避 VAC 信任冲突)。
pub struct DynamicSteamBridge {
    state: Arc<DynamicBridgeState>,
}

impl DynamicSteamBridge {
    pub fn new(base_dir: impl AsRef<Path>, enabled: bool) -> Self {
        Self::with_hooks_dirs([default_hooks_dir(base_dir.as_ref())], enabled)
    }

    pub fn with_hooks_dirs<I, P>(hooks_dirs: I, enabled: bool) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        let mut deduped = Vec::new();
        for dir in hooks_dirs {
            let dir = dir.into();
            if !deduped.contains(&dir) {
                deduped.push(dir);
            }
        }
        Self {
            state: Arc::new(DynamicBridgeState::new(deduped, enabled)),
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.state.set_enabled(enabled);
    }
}

#[async_trait]
impl SteamBridge for DynamicSteamBridge {
    async fn capabilities(&self) -> SteamCapabilities {
        let state = self.state.clone();
        match tokio::task::spawn_blocking(move || state.ensure_loaded().map(|(_, c)| c)).await {
            Ok(Ok(caps)) => caps,
            Ok(Err(err)) => SteamCapabilities {
                bridge_available: false,
                bridge_initialized: false,
                bridge_version: None,
                current_user_steam_id: None,
                last_error: Some(err.to_string()),
            },
            Err(err) => SteamCapabilities {
                bridge_available: false,
                bridge_initialized: false,
                bridge_version: None,
                current_user_steam_id: None,
                last_error: Some(err.to_string()),
            },
        }
    }

    async fn fetch_items(
        &self,
        ids: &[WorkshopId],
    ) -> Result<Vec<WorkshopFetchOutcome>, BridgeError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let id_strings: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        let state = self.state.clone();
        let val = tokio::task::spawn_blocking(move || {
            state.call_sync("get_details", json!({ "ids": id_strings }))
        })
        .await
        .map_err(|e| BridgeError::CallFailed(e.to_string()))??;

        let arr = val.as_array().cloned().unwrap_or_default();
        let now = Utc::now();
        let mut outcomes = Vec::with_capacity(arr.len());
        for raw in arr {
            if sdk_value_is_foreign_app(&raw) {
                if let Some(wid) = raw
                    .get("publishedfileid")
                    .and_then(Value::as_str)
                    .and_then(|s| WorkshopId::from_str(s).ok())
                {
                    outcomes.push(WorkshopFetchOutcome::Removed {
                        workshop_id: wid,
                        source: MetadataSource::SteamworksSdk,
                        observed_at: now,
                        reason: Some("非求生之路 2 创意工坊条目".to_string()),
                    });
                }
                continue;
            }
            if let Some(item) = parse_sdk_item_value(&raw) {
                outcomes.push(WorkshopFetchOutcome::Found { item });
            }
        }
        Ok(outcomes)
    }

    async fn fetch_collection(
        &self,
        collection_id: WorkshopId,
    ) -> Result<WorkshopCollectionRecord, BridgeError> {
        let cid_str = collection_id.to_string();
        let state = self.state.clone();
        let val = tokio::task::spawn_blocking(move || {
            state.call_sync("query_collection", json!({ "workshopId": cid_str }))
        })
        .await
        .map_err(|e| BridgeError::CallFailed(e.to_string()))??;

        if val.get("collection").is_some_and(sdk_value_is_foreign_app) {
            return Ok(WorkshopCollectionRecord {
                collection_id,
                status: WorkshopItemStatus::Removed,
                title: None,
                description: None,
                preview_url: None,
                child_ids: Vec::new(),
                items: Vec::new(),
                source: MetadataSource::SteamworksSdk,
                fetched_at: Utc::now(),
            });
        }

        let title = val
            .get("collection")
            .and_then(|c| c.get("title"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let description = val
            .get("collection")
            .and_then(|c| c.get("description"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let preview_url = val
            .get("collection")
            .and_then(|c| c.get("preview_url"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let raw_items = val
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let items: Vec<WorkshopItemRecord> =
            raw_items.iter().filter_map(parse_sdk_item_value).collect();
        let child_ids = items.iter().map(|i| i.workshop_id).collect();

        Ok(WorkshopCollectionRecord {
            collection_id,
            status: WorkshopItemStatus::Active,
            title,
            description,
            preview_url,
            child_ids,
            items,
            source: MetadataSource::SteamworksSdk,
            fetched_at: Utc::now(),
        })
    }

    async fn subscribed_items(&self) -> Result<Vec<SubscribedItemInfo>, BridgeError> {
        let state = self.state.clone();
        let val =
            tokio::task::spawn_blocking(move || state.call_sync("get_subscribed_items", json!({})))
                .await
                .map_err(|e| BridgeError::CallFailed(e.to_string()))??;

        let arr = val
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for entry in arr {
            let Some(wid) = entry
                .get("workshopId")
                .and_then(Value::as_str)
                .and_then(|s| WorkshopId::from_str(s).ok())
            else {
                continue;
            };
            let item_state = entry
                .get("itemState")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            out.push(SubscribedItemInfo {
                workshop_id: wid,
                item_state,
                install_folder: entry
                    .get("installFolder")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                size_on_disk: entry.get("sizeOnDisk").and_then(Value::as_u64),
            });
        }
        Ok(out)
    }

    async fn request_download(&self, id: WorkshopId) -> Result<(), BridgeError> {
        let wid_str = id.to_string();
        let state = self.state.clone();
        let val = tokio::task::spawn_blocking(move || {
            state.call_sync("request_download", json!({ "workshopId": wid_str }))
        })
        .await
        .map_err(|e| BridgeError::CallFailed(e.to_string()))??;

        if val
            .get("accepted")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            Ok(())
        } else {
            Err(BridgeError::CallFailed(
                val.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Steam SDK 拒绝下载请求")
                    .to_string(),
            ))
        }
    }

    async fn download_status(&self, id: WorkshopId) -> Result<BridgeDownloadStatus, BridgeError> {
        let wid_str = id.to_string();
        let state = self.state.clone();
        let val = tokio::task::spawn_blocking(move || {
            state.call_sync("get_download_status", json!({ "workshopId": wid_str }))
        })
        .await
        .map_err(|e| BridgeError::CallFailed(e.to_string()))??;
        serde_json::from_value(val).map_err(|e| BridgeError::Serialization(e.to_string()))
    }

    async fn shutdown(&self) {
        let state = self.state.clone();
        let _ = tokio::task::spawn_blocking(move || state.unload_sync()).await;
    }
}
