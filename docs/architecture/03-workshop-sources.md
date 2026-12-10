# 03. 创意工坊多源管道

## 1. `WorkshopProvider` 抽象

在 `crates/l4a-core/src/workshop/provider.rs` 中，所有数据源统一实现 `WorkshopProvider` Trait：

```rust
#[async_trait]
pub trait WorkshopProvider: Send + Sync {
    fn name(&self) -> &str;
    fn source_kind(&self) -> MetadataSource;
    fn capabilities(&self) -> ProviderCapabilities;
    async fn fetch_items(&self, ids: &[WorkshopId]) -> Result<Vec<WorkshopFetchOutcome>, WorkshopError>;
    async fn fetch_collection(&self, id: WorkshopId) -> Result<WorkshopCollectionRecord, WorkshopError>;
    async fn search(&self, query: &SearchQuery) -> Result<SearchResponse, WorkshopError>;
}
```

## 2. 内置数据源与能力边界

| 数据源 | 实现类 | `dependencies` | `file_url` | 下架检测 | 说明 |
| --- | --- | --- | --- | --- | --- |
| 自托管后端 | `CatalogBackendProvider` | 是 | 是 | 是 | 默认优先（服务端基于 SteamKit CM 直连缓存，免除客户端 SDK/VAC 限制） |
| Steamworks SDK | `SteamBridgeProvider` | 是 | **否** | 部分 | 无 HTTP 限流，能准确给出依赖树，但会占用游戏进程身份触发 VAC 提示 |
| Steam Web API | `SteamWebApiProvider` | **否** | 是 | 是 (`result=9/15`) | 免鉴权公开接口，能拿到 CDN 直链与下架状态 |

## 3. 智能合并路由 (`WorkshopResolver`)

v1 中 Steamworks SDK 查到模组但缺少 `file_url` 时不得不额外写散落的回落代码。v2 中 `WorkshopResolver` 按配置顺序依次查询：
1. 未命中的 ID 自动向下游 Provider 回落；
2. 已命中但缺少 `file_url` 或尚未经权威依赖源 (`provides_dependencies`) 核验的记录，才会向具备对应能力的后续 Provider 请求并**原地合并缺失字段**（若 `CatalogBackendProvider` 已确认某条目无前置依赖，则直接标记权威完成，绝不无谓唤醒 `SteamBridgeProvider`）。
