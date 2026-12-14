use crate::*;
use std::path::PathBuf;
use ts_rs::{Config, TS};

fn normalize_decl(raw: &str) -> String {
    let body = raw
        .replace(": bigint", ": number")
        .replace("Array<bigint>", "Array<number>")
        .replace("bigint |", "number |")
        .replace("| bigint", "| number")
        .replace("{ [key in string]?: string }", "Record<string, string>")
        .replace("{ [key in string]: string }", "Record<string, string>")
        .replace("Array<", "__ARR__")
        .replace('"', "'");

    // Convert `Array<T>` -> `T[]` for simple element types, matching repo TS style.
    let mut out = String::with_capacity(body.len());
    let mut rest = body.as_str();
    while let Some(idx) = rest.find("__ARR__") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + "__ARR__".len()..];
        if let Some(end) = after.find('>') {
            let inner = &after[..end];
            if !inner.contains('<') && !inner.contains('|') && !inner.contains('{') {
                out.push_str(inner);
                out.push_str("[]");
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str("Array<");
        rest = after;
    }
    out.push_str(rest);
    if out.starts_with("export ") {
        out
    } else {
        format!("export {out}")
    }
}

fn render_protocol_ts() -> String {
    let cfg = Config::default();
    let decls: Vec<String> = vec![
        // IDs
        AddonId::decl(&cfg),
        WorkshopId::decl(&cfg),
        BundleId::decl(&cfg),
        FolderId::decl(&cfg),
        ProfileId::decl(&cfg),
        IssueId::decl(&cfg),
        TaskId::decl(&cfg),
        // Workshop
        WorkshopItemStatus::decl(&cfg),
        WorkshopFileType::decl(&cfg),
        MetadataSource::decl(&cfg),
        WorkshopDependency::decl(&cfg),
        WorkshopPreview::decl(&cfg),
        WorkshopItemRecord::decl(&cfg),
        SearchSource::decl(&cfg),
        SearchQuery::decl(&cfg),
        SearchResponse::decl(&cfg),
        // Content Filter
        FilterScoreTarget::decl(&cfg),
        FlaggedItemAction::decl(&cfg),
        FilterFailureDisplay::decl(&cfg),
        ExclusionDisplayLevel::decl(&cfg),
        LocalFilterServiceState::decl(&cfg),
        FilterDecisionSource::decl(&cfg),
        FilterProbabilities::decl(&cfg),
        ClientFilterConfig::decl(&cfg),
        FilterCacheClearResult::decl(&cfg),
        LocalFilterStatus::decl(&cfg),
        FilterExclusionRecord::decl(&cfg),
        UpsertFilterExclusionRequest::decl(&cfg),
        FilterEvaluationTarget::decl(&cfg),
        FilterItemVerdict::decl(&cfg),
        FilterTargetOutcome::decl(&cfg),
        FilterEvaluationItemResult::decl(&cfg),
        FilterEvaluationBatchResponse::decl(&cfg),
        // Game Hotplug
        GameInstanceState::decl(&cfg),
        GameSessionPhase::decl(&cfg),
        GameInstanceStatus::decl(&cfg),
        LaunchGameRequest::decl(&cfg),
        HotplugSyncReport::decl(&cfg),
        // Desktop Core / Addons / Reconcile / Organize / Events
        AddonDirType::decl(&cfg),
        InstallState::decl(&cfg),
        AddonNamePreference::decl(&cfg),
        InvalidCharReplace::decl(&cfg),
        MapEntry::decl(&cfg),
        AddonSummary::decl(&cfg),
        RenameRuleConfig::decl(&cfg),
        RenamePreviewItem::decl(&cfg),
        DesktopErrorCode::decl(&cfg),
        DesktopError::decl(&cfg),
        AddonOperationOutcome::decl(&cfg),
        AddonOperationResult::decl(&cfg),
        AddonBatchReport::decl(&cfg),
        GameUpdateDummyPolicy::decl(&cfg),
        AppConfig::decl(&cfg),
        TaskKind::decl(&cfg),
        TaskStatus::decl(&cfg),
        TaskRecord::decl(&cfg),
        ReconcileIssueKind::decl(&cfg),
        ReconcileAction::decl(&cfg),
        ReconcileBatchItem::decl(&cfg),
        ReconcileItemResult::decl(&cfg),
        ReconcileBatchReport::decl(&cfg),
        ReconcileIssue::decl(&cfg),
        UpdateAvailableItem::decl(&cfg),
        RemovedUpstreamItem::decl(&cfg),
        ObsoleteDependencyHint::decl(&cfg),
        DependencyDiff::decl(&cfg),
        CollectionSyncDiff::decl(&cfg),
        SyncReport::decl(&cfg),
        BundleKind::decl(&cfg),
        BundleRecord::decl(&cfg),
        TrackedCollectionRecord::decl(&cfg),
        FolderMode::decl(&cfg),
        FolderDeletePolicy::decl(&cfg),
        AddonFolder::decl(&cfg),
        SaveFolderRequest::decl(&cfg),
        FolderToggleReport::decl(&cfg),
        LoadoutProfile::decl(&cfg),
        ProfileApplyReport::decl(&cfg),
        LoadPriorityState::decl(&cfg),
        LoadPriorityApplyReport::decl(&cfg),
        DashboardSnapshot::decl(&cfg),
        DependencyCheckResult::decl(&cfg),
        CoreEvent::decl(&cfg),
        // Catalog Server & MCP
        SteamAuthMode::decl(&cfg),
        SteamConnectionState::decl(&cfg),
        SteamAuthFlowKind::decl(&cfg),
        SteamAuthFlowState::decl(&cfg),
        AdminLoginResponse::decl(&cfg),
        AdminSessionInfo::decl(&cfg),
        SteamAuthFlowStatus::decl(&cfg),
        CatalogSteamStatus::decl(&cfg),
        CatalogSyncConfigDto::decl(&cfg),
        CatalogSyncStatus::decl(&cfg),
        CatalogStats::decl(&cfg),
        CatalogMcpToolDescriptionsDto::decl(&cfg),
        CatalogMcpConfigDto::decl(&cfg),
        CatalogMcpStatus::decl(&cfg),
        CatalogOverviewResponse::decl(&cfg),
        AdminFetchUpstreamResponse::decl(&cfg),
        AdminItemOverrideRequest::decl(&cfg),
        ItemRevisionEntry::decl(&cfg),
        AdminItemDetailResponse::decl(&cfg),
        AuditLogEntry::decl(&cfg),
    ];

    let mut out = String::from(
        "// Auto-generated from crates/l4a-protocol via ts-rs.\n\
         // Regenerate with: UPDATE_TS_BINDINGS=1 cargo test -p l4a-protocol ts_bindings_are_up_to_date\n\n",
    );
    for decl in decls {
        out.push_str(&normalize_decl(&decl));
        out.push_str("\n\n");
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out.replace("\r\n", "\n")
}

#[test]
fn ts_bindings_are_up_to_date() {
    let target =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/shared/protocol.generated.ts");
    let rendered = render_protocol_ts();
    if std::env::var_os("UPDATE_TS_BINDINGS").is_some() {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&target, &rendered).unwrap();
        return;
    }
    let existing = std::fs::read_to_string(&target)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert_eq!(
        existing, rendered,
        "src/shared/protocol.generated.ts is out of date; run `UPDATE_TS_BINDINGS=1 cargo test -p l4a-protocol ts_bindings_are_up_to_date`"
    );
}
