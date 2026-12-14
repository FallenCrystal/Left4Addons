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
    macro_rules! decls {
        ($($ty:ident),+ $(,)?) => { vec![$($ty::decl(&cfg)),+] };
    }
    let decls: Vec<String> = decls! {
        // IDs
        AddonId, WorkshopId, BundleId, FolderId, ProfileId, IssueId, TaskId,
        // Workshop
        WorkshopItemStatus, WorkshopFileType, MetadataSource, WorkshopDependency, WorkshopPreview,
        WorkshopItemRecord, SearchSource, SearchQuery, SearchResponse,
        // Content Filter
        FilterScoreTarget, FlaggedItemAction, FilterFailureDisplay, ExclusionDisplayLevel,
        LocalFilterServiceState, FilterDecisionSource, FilterProbabilities, ClientFilterConfig,
        FilterCacheClearResult, LocalFilterStatus, FilterExclusionRecord,
        UpsertFilterExclusionRequest, FilterEvaluationTarget, FilterItemVerdict,
        FilterTargetOutcome, FilterEvaluationItemResult, FilterEvaluationBatchResponse,
        // Game Hotplug
        GameInstanceState, GameSessionPhase, GameInstanceStatus, LaunchGameRequest,
        HotplugSyncReport,
        // Desktop Core / Addons / Reconcile / Organize / Events
        AddonDirType, InstallState, AddonNamePreference, InvalidCharReplace, MapEntry,
        AddonSummary, RenameRuleConfig, RenamePreviewItem, DesktopErrorCode, DesktopError,
        AddonOperationOutcome, AddonOperationResult, AddonBatchReport, GameUpdateDummyPolicy,
        AppConfig, TaskKind, TaskStatus, TaskRecord, ReconcileIssueKind, ReconcileAction,
        ReconcileBatchItem, ReconcileItemResult, ReconcileBatchReport, ReconcileIssue,
        UpdateAvailableItem, RemovedUpstreamItem, ObsoleteDependencyHint, DependencyDiff,
        CollectionSyncDiff, SyncReport, BundleKind, BundleRecord, TrackedCollectionRecord,
        FolderMode, FolderDeletePolicy, AddonFolder, SaveFolderRequest, FolderToggleReport,
        LoadoutProfile, ProfileApplyReport, LoadPriorityState, LoadPriorityApplyReport,
        DashboardSnapshot, DependencyCheckResult, CoreEvent,
        // Catalog Server & MCP
        SteamAuthMode, SteamConnectionState, SteamAuthFlowKind, SteamAuthFlowState,
        AdminLoginResponse, AdminSessionInfo, SteamAuthFlowStatus, CatalogSteamStatus,
        CatalogSyncConfigDto, CatalogSyncStatus, CatalogStats, CatalogMcpToolDescriptionsDto,
        CatalogMcpConfigDto, CatalogMcpStatus, CatalogOverviewResponse, AdminFetchUpstreamResponse,
        AdminItemOverrideRequest, ItemRevisionEntry, AdminItemDetailResponse, AuditLogEntry,
    };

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
