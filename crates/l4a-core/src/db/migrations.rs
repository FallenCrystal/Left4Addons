use crate::error::CoreError;
use rusqlite::{Connection, Transaction, TransactionBehavior};

pub fn run_migrations(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS addons (
            id TEXT PRIMARY KEY,
            workshop_id INTEGER,
            title TEXT NOT NULL,
            author TEXT,
            version TEXT,
            install_state TEXT NOT NULL,
            primary_dir TEXT,
            enabled INTEGER NOT NULL DEFAULT 1,
            current_file_name TEXT,
            current_path TEXT,
            content_hash TEXT,
            file_size INTEGER NOT NULL DEFAULT 0,
            files_count INTEGER NOT NULL DEFAULT 0,
            cover_image TEXT,
            categories_json TEXT NOT NULL DEFAULT '[]',
            content_tags_json TEXT NOT NULL DEFAULT '[]',
            maps_json TEXT NOT NULL DEFAULT '[]',
            addon_info_json TEXT NOT NULL DEFAULT '{}',
            has_dummy_bypass INTEGER NOT NULL DEFAULT 0,
            local_time_updated INTEGER,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_addons_workshop_id ON addons(workshop_id);
        CREATE INDEX IF NOT EXISTS idx_addons_content_hash ON addons(content_hash);

        CREATE TABLE IF NOT EXISTS physical_files (
            path TEXT PRIMARY KEY,
            dir_type TEXT NOT NULL,
            file_name TEXT NOT NULL,
            enabled INTEGER NOT NULL,
            role TEXT NOT NULL,
            workshop_id INTEGER,
            content_hash TEXT,
            dummy_original_hash TEXT,
            dummy_original_time_updated INTEGER,
            file_size INTEGER NOT NULL,
            modified_at INTEGER NOT NULL,
            addon_id TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_physical_files_wid ON physical_files(workshop_id);

        CREATE TABLE IF NOT EXISTS workshop_snapshots (
            workshop_id INTEGER PRIMARY KEY,
            file_type TEXT NOT NULL,
            status TEXT NOT NULL,
            title TEXT NOT NULL,
            description TEXT,
            creator_steam_id TEXT,
            creator_name TEXT,
            preview_url TEXT,
            file_url TEXT,
            file_size INTEGER,
            time_created INTEGER,
            time_updated INTEGER,
            tags_json TEXT NOT NULL DEFAULT '[]',
            collection_children_json TEXT NOT NULL DEFAULT '[]',
            source TEXT NOT NULL,
            fetched_at TEXT NOT NULL,
            removed_detected_at TEXT
        );

        CREATE TABLE IF NOT EXISTS workshop_dependencies (
            parent_workshop_id INTEGER NOT NULL,
            dep_workshop_id INTEGER NOT NULL,
            dep_title TEXT,
            required INTEGER NOT NULL DEFAULT 1,
            status TEXT NOT NULL DEFAULT 'active',
            updated_at TEXT NOT NULL,
            PRIMARY KEY (parent_workshop_id, dep_workshop_id)
        );
        CREATE INDEX IF NOT EXISTS idx_workshop_deps_dep_status ON workshop_dependencies(dep_workshop_id, status);

        CREATE TABLE IF NOT EXISTS bundles (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            locked INTEGER NOT NULL DEFAULT 0,
            maps_json TEXT NOT NULL DEFAULT '[]',
            cover_image TEXT
        );

        CREATE TABLE IF NOT EXISTS bundle_members (
            bundle_id TEXT NOT NULL,
            addon_id TEXT NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bundle_id, addon_id),
            FOREIGN KEY (bundle_id) REFERENCES bundles(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS tracked_collections (
            collection_id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            description TEXT,
            auto_sync INTEGER NOT NULL DEFAULT 0,
            removed_upstream_json TEXT NOT NULL DEFAULT '[]',
            last_synced_at TEXT
        );

        CREATE TABLE IF NOT EXISTS collection_items (
            collection_id INTEGER NOT NULL,
            workshop_id INTEGER NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (collection_id, workshop_id),
            FOREIGN KEY (collection_id) REFERENCES tracked_collections(collection_id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS user_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            tags_json TEXT NOT NULL DEFAULT '[]',
            color TEXT
        );

        CREATE TABLE IF NOT EXISTS user_group_addons (
            group_id TEXT NOT NULL,
            addon_id TEXT NOT NULL,
            PRIMARY KEY (group_id, addon_id),
            FOREIGN KEY (group_id) REFERENCES user_groups(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS org_folders (
            id TEXT PRIMARY KEY,
            parent_id TEXT,
            name TEXT NOT NULL,
            mode TEXT NOT NULL DEFAULT 'normal',
            color TEXT,
            note TEXT NOT NULL DEFAULT '',
            sort_order INTEGER NOT NULL DEFAULT 0,
            last_enabled_json TEXT NOT NULL DEFAULT '[]',
            FOREIGN KEY (parent_id) REFERENCES org_folders(id) ON DELETE SET NULL
        );
        CREATE INDEX IF NOT EXISTS idx_org_folders_parent ON org_folders(parent_id, sort_order);

        CREATE TABLE IF NOT EXISTS org_folder_addons (
            addon_id TEXT PRIMARY KEY,
            folder_id TEXT NOT NULL,
            sort_order INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (folder_id) REFERENCES org_folders(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_org_folder_addons_folder ON org_folder_addons(folder_id, sort_order);

        CREATE TABLE IF NOT EXISTS loadout_profiles (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT ''
        );

        CREATE TABLE IF NOT EXISTS profile_addons (
            profile_id TEXT NOT NULL,
            addon_id TEXT NOT NULL,
            PRIMARY KEY (profile_id, addon_id),
            FOREIGN KEY (profile_id) REFERENCES loadout_profiles(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS addon_load_order (
            addon_id TEXT PRIMARY KEY,
            position INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_addon_load_order_pos ON addon_load_order(position ASC, addon_id ASC);

        CREATE TABLE IF NOT EXISTS reconcile_issues (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            workshop_id INTEGER,
            addon_id TEXT,
            loading_path TEXT,
            workshop_path TEXT,
            summary TEXT NOT NULL,
            recommended_action TEXT NOT NULL,
            available_actions_json TEXT NOT NULL,
            resolved INTEGER NOT NULL DEFAULT 0,
            detected_at TEXT NOT NULL,
            state_fingerprint TEXT NOT NULL DEFAULT ''
        );

        CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            status TEXT NOT NULL,
            target_id TEXT NOT NULL,
            target_title TEXT,
            progress_percent INTEGER NOT NULL DEFAULT 0,
            message TEXT,
            error TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS filter_exclusions (
            addon_id TEXT PRIMARY KEY,
            display_level TEXT NOT NULL,
            bind_fingerprint INTEGER NOT NULL DEFAULT 0,
            bound_fingerprint TEXT,
            note TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS filter_verdicts (
            target_key TEXT NOT NULL,
            content_sig TEXT NOT NULL,
            policy_sig TEXT NOT NULL,
            verdict_json TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            addon_state_sig TEXT,
            PRIMARY KEY (target_key, policy_sig)
        );
        CREATE INDEX IF NOT EXISTS idx_filter_verdicts_policy_sig ON filter_verdicts(policy_sig);
        "#,
    )?;

    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    ensure_column_exists(
        &tx,
        "addons",
        "content_tags_json",
        "ALTER TABLE addons ADD COLUMN content_tags_json TEXT NOT NULL DEFAULT '[]'",
    )?;
    ensure_column_exists(
        &tx,
        "reconcile_issues",
        "state_fingerprint",
        "ALTER TABLE reconcile_issues ADD COLUMN state_fingerprint TEXT NOT NULL DEFAULT ''",
    )?;
    ensure_column_exists(
        &tx,
        "tasks",
        "target_title",
        "ALTER TABLE tasks ADD COLUMN target_title TEXT",
    )?;
    ensure_column_exists(
        &tx,
        "filter_verdicts",
        "addon_state_sig",
        "ALTER TABLE filter_verdicts ADD COLUMN addon_state_sig TEXT",
    )?;

    // Force the next scan to re-extract metadata with the corrected VPK parser.
    let applied = tx
        .prepare("SELECT 1 FROM schema_migrations WHERE version = 2")?
        .exists([])?;
    if !applied {
        tx.execute("DELETE FROM physical_files", [])?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (2, datetime('now'))",
            [],
        )?;
    }

    // Migrate legacy flat user_groups into top-level org_folders while keeping legacy tables untouched.
    let v3_applied = tx
        .prepare("SELECT 1 FROM schema_migrations WHERE version = 3")?
        .exists([])?;
    if !v3_applied {
        let legacy_groups = tx
            .prepare("SELECT id, name, tags_json, color FROM user_groups ORDER BY name COLLATE NOCASE ASC, id ASC")?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        for (idx, (raw_id, raw_name, tags_json, color)) in legacy_groups.into_iter().enumerate() {
            let folder_id = raw_id.trim();
            if folder_id.is_empty() {
                continue;
            }
            let name = match raw_name.trim() {
                "" => folder_id,
                trimmed => trimmed,
            };
            let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
            let note = tags
                .into_iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            tx.execute(
                "INSERT OR IGNORE INTO org_folders (id, parent_id, name, mode, color, note, sort_order, last_enabled_json)
                 VALUES (?1, NULL, ?2, 'normal', ?3, ?4, ?5, '[]')",
                rusqlite::params![folder_id, name, color, note, idx as i64],
            )?;

            let member_ids = tx
                .prepare("SELECT addon_id FROM user_group_addons WHERE group_id = ?1 ORDER BY addon_id ASC")?
                .query_map(rusqlite::params![&raw_id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;

            for (pos, addon_id) in member_ids.into_iter().enumerate() {
                let trimmed_aid = addon_id.trim();
                if !trimmed_aid.is_empty() {
                    tx.execute(
                        "INSERT OR IGNORE INTO org_folder_addons (addon_id, folder_id, sort_order) VALUES (?1, ?2, ?3)",
                        rusqlite::params![trimmed_aid, folder_id, pos as i64],
                    )?;
                }
            }
        }

        crate::db::LocalDb::align_bundle_folders_tx(&tx)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (3, datetime('now'))",
            [],
        )?;
    }

    let v4_applied = tx
        .prepare("SELECT 1 FROM schema_migrations WHERE version = 4")?
        .exists([])?;
    if !v4_applied {
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (4, datetime('now'))",
            [],
        )?;
    }

    // Force a one-time VPK header rescan so existing installed addons receive detected content_tags.
    let v5_applied = tx
        .prepare("SELECT 1 FROM schema_migrations WHERE version = 5")?
        .exists([])?;
    if !v5_applied {
        tx.execute("DELETE FROM physical_files", [])?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (5, datetime('now'))",
            [],
        )?;
    }

    tx.commit()?;

    Ok(())
}

fn ensure_column_exists(
    conn: &Connection,
    table: &str,
    column: &str,
    alter_sql: &str,
) -> Result<(), CoreError> {
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma)?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    if !cols.iter().any(|c| c == column) {
        conn.execute(alter_sql, [])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::db::LocalDb;
    use l4a_protocol::{AddonId, FolderMode, WorkshopId};
    use rusqlite::Connection;
    use tempfile::tempdir;

    #[test]
    fn migration_v3_imports_legacy_user_groups_into_org_folders_once() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("legacy.db");

        // Create a pre-v3 schema with legacy user_groups rows
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
                INSERT INTO schema_migrations (version, applied_at) VALUES (1, datetime('now'));
                INSERT INTO schema_migrations (version, applied_at) VALUES (2, datetime('now'));
                CREATE TABLE user_groups (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    tags_json TEXT NOT NULL,
                    color TEXT
                );
                CREATE TABLE user_group_addons (
                    group_id TEXT NOT NULL,
                    addon_id TEXT NOT NULL,
                    PRIMARY KEY (group_id, addon_id)
                );
                CREATE TABLE bundles (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    locked INTEGER NOT NULL DEFAULT 0,
                    maps_json TEXT NOT NULL DEFAULT '[]',
                    cover_image TEXT
                );
                CREATE TABLE bundle_members (
                    bundle_id TEXT NOT NULL,
                    addon_id TEXT NOT NULL,
                    position INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (bundle_id, addon_id)
                );
                INSERT INTO user_groups (id, name, tags_json, color)
                VALUES ('grp-1', 'Campaigns', '["coop","favorite"]', '#246A4D');
                INSERT INTO user_group_addons (group_id, addon_id)
                VALUES ('grp-1', 'ws:100'), ('grp-1', 'ws:200');
                INSERT INTO bundles (id, name, kind) VALUES ('b-1', 'Two-Part', 'campaign_parts');
                INSERT INTO bundle_members (bundle_id, addon_id, position)
                VALUES ('b-1', 'ws:200', 0), ('b-1', 'ws:300', 1);
                "#,
            )
            .unwrap();
        }

        // Opening LocalDb runs migration v3 automatically and aligns split bundle members
        let db = LocalDb::open(&db_path).unwrap();
        let folders = db.list_folders().unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].id.0, "grp-1");
        assert_eq!(folders[0].parent_id, None);
        assert_eq!(folders[0].name, "Campaigns");
        assert_eq!(folders[0].mode, FolderMode::Normal);
        assert_eq!(folders[0].color.as_deref(), Some("#246A4D"));
        assert_eq!(folders[0].note, "coop, favorite");
        assert_eq!(
            folders[0].addon_ids,
            vec![
                AddonId::from_workshop_id(WorkshopId::new(100).unwrap()),
                AddonId::from_workshop_id(WorkshopId::new(200).unwrap()),
                AddonId::from_workshop_id(WorkshopId::new(300).unwrap()),
            ]
        );
    }

    #[test]
    fn migration_v3_to_v4_creates_addon_load_order_and_is_idempotent() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("v3.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
                INSERT INTO schema_migrations (version, applied_at) VALUES (1, datetime('now'));
                INSERT INTO schema_migrations (version, applied_at) VALUES (2, datetime('now'));
                INSERT INTO schema_migrations (version, applied_at) VALUES (3, datetime('now'));
                "#,
            )
            .unwrap();
        }

        let id1 = AddonId::from_workshop_id(WorkshopId::new(1001).unwrap());
        let id2 = AddonId::from_workshop_id(WorkshopId::new(1002).unwrap());
        {
            let db = LocalDb::open(&db_path).unwrap();
            assert!(db.list_load_order().unwrap().is_empty());
            db.replace_load_order(&[id2.clone(), id1.clone()]).unwrap();
            assert_eq!(
                db.list_load_order().unwrap(),
                vec![id2.clone(), id1.clone()]
            );
        }

        // Re-opening must be idempotent and preserve existing addon_load_order rows.
        let reopened = LocalDb::open(&db_path).unwrap();
        assert_eq!(reopened.list_load_order().unwrap(), vec![id2, id1]);
    }

    #[test]
    fn migration_v4_to_v5_adds_content_tags_column_and_invalidates_physical_files_once() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("v4.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
                INSERT INTO schema_migrations (version, applied_at) VALUES (1, datetime('now'));
                INSERT INTO schema_migrations (version, applied_at) VALUES (2, datetime('now'));
                INSERT INTO schema_migrations (version, applied_at) VALUES (3, datetime('now'));
                INSERT INTO schema_migrations (version, applied_at) VALUES (4, datetime('now'));
                CREATE TABLE addons (
                    id TEXT PRIMARY KEY,
                    workshop_id INTEGER,
                    title TEXT NOT NULL,
                    author TEXT,
                    version TEXT,
                    install_state TEXT NOT NULL,
                    primary_dir TEXT,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    current_file_name TEXT,
                    current_path TEXT,
                    content_hash TEXT,
                    file_size INTEGER NOT NULL DEFAULT 0,
                    files_count INTEGER NOT NULL DEFAULT 0,
                    cover_image TEXT,
                    categories_json TEXT NOT NULL DEFAULT '[]',
                    maps_json TEXT NOT NULL DEFAULT '[]',
                    addon_info_json TEXT NOT NULL DEFAULT '{}',
                    has_dummy_bypass INTEGER NOT NULL DEFAULT 0,
                    local_time_updated INTEGER,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE physical_files (
                    path TEXT PRIMARY KEY,
                    dir_type TEXT NOT NULL,
                    file_name TEXT NOT NULL,
                    enabled INTEGER NOT NULL,
                    role TEXT NOT NULL,
                    workshop_id INTEGER,
                    content_hash TEXT,
                    dummy_original_hash TEXT,
                    dummy_original_time_updated INTEGER,
                    file_size INTEGER NOT NULL,
                    modified_at INTEGER NOT NULL,
                    addon_id TEXT
                );
                INSERT INTO physical_files (
                    path, dir_type, file_name, enabled, role, file_size, modified_at
                ) VALUES ('/addons/test.vpk', 'loading', 'test.vpk', 1, 'real_addon', 128, 1);
                "#,
            )
            .unwrap();
        }

        let db = LocalDb::open(&db_path).unwrap();
        assert!(db.list_physical_files().unwrap().is_empty());
        assert!(db.list_addons().unwrap().is_empty());

        // Re-opening after v5 must be idempotent and NOT wipe physical_files again.
        db.replace_physical_files(&[crate::db::repo::PhysicalFileRow {
            record: l4a_protocol::PhysicalFileRecord {
                path: "/addons/test.vpk".into(),
                dir_type: l4a_protocol::AddonDirType::Loading,
                file_name: "test.vpk".into(),
                enabled: true,
                role: l4a_protocol::FileRole::RealAddon,
                workshop_id: None,
                content_hash: None,
                dummy_original_hash: None,
                dummy_original_time_updated: None,
                file_size: 128,
                modified_at: 1,
            },
            addon_id: None,
        }])
        .unwrap();
        drop(db);

        let reopened = LocalDb::open(&db_path).unwrap();
        assert_eq!(reopened.list_physical_files().unwrap().len(), 1);
    }
}
