mod read;
mod write;

pub(super) use write::dependency_requirements;

#[cfg(test)]
mod tests {
    use crate::db::ServerRepo;
    use chrono::Utc;
    use l4a_protocol::{
        MetadataSource, WorkshopDependency, WorkshopFileType, WorkshopId, WorkshopItemRecord,
        WorkshopItemStatus,
    };

    fn sample_item(id: u64, file_type: WorkshopFileType) -> WorkshopItemRecord {
        WorkshopItemRecord {
            workshop_id: WorkshopId(id),
            file_type,
            status: WorkshopItemStatus::Active,
            title: format!("Item {id}"),
            description: None,
            creator_steam_id: None,
            creator_name: None,
            preview_url: None,
            previews: Vec::new(),
            file_url: None,
            file_size: None,
            time_created: Some(100),
            time_updated: Some(200),
            tags: Vec::new(),
            dependencies: Vec::new(),
            collection_children: Vec::new(),
            subscriptions: Some(10),
            favorites: None,
            source: MetadataSource::SteamKit,
            fetched_at: Utc::now(),
        }
    }

    #[test]
    fn batch_hydration_preserves_order_deduplicates_and_hydrates_sorted_active_deps() {
        let repo = ServerRepo::open_in_memory().unwrap();
        let mut item10 = sample_item(10, WorkshopFileType::Item);
        item10.dependencies = vec![
            WorkshopDependency {
                workshop_id: WorkshopId(300),
                title: Some("Dep 300".into()),
                required: false,
            },
            WorkshopDependency {
                workshop_id: WorkshopId(100),
                title: Some("Dep 100".into()),
                required: true,
            },
            WorkshopDependency {
                workshop_id: WorkshopId(200),
                title: Some("Secret Dep".into()),
                required: true,
            },
        ];
        let mut item20 = sample_item(20, WorkshopFileType::Item);
        item20.dependencies = vec![WorkshopDependency {
            workshop_id: WorkshopId(150),
            title: Some("Dep 150".into()),
            required: true,
        }];
        let mut private_dep = sample_item(200, WorkshopFileType::Item);
        private_dep.status = WorkshopItemStatus::PrivateOrUnavailable;

        let mut col = sample_item(30, WorkshopFileType::Collection);
        col.collection_children = vec![WorkshopId(20), WorkshopId(999), WorkshopId(10)];

        repo.upsert_item(&private_dep, false, true).unwrap();
        repo.upsert_item(&item10, false, true).unwrap();
        repo.upsert_item(&item20, false, true).unwrap();
        repo.upsert_item(&col, false, true).unwrap();

        // Mark one dependency as removed_upstream to confirm only active deps are hydrated.
        repo.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO workshop_item_dependencies
                    (parent_workshop_id, dep_workshop_id, dep_title, required, status, updated_at)
                 VALUES (10, 400, 'Old Dep', 1, 'removed_upstream', datetime('now'))",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let (found, missing) = repo
            .get_batch(&[
                WorkshopId(20),
                WorkshopId(999),
                WorkshopId(10),
                WorkshopId(20),
            ])
            .unwrap();
        assert_eq!(missing, vec![WorkshopId(999)]);
        assert_eq!(
            found
                .iter()
                .map(|m| m.record.workshop_id)
                .collect::<Vec<_>>(),
            vec![WorkshopId(20), WorkshopId(10), WorkshopId(20)]
        );
        assert_eq!(
            found[1]
                .record
                .dependencies
                .iter()
                .map(|d| (d.workshop_id, d.title.as_deref(), d.required))
                .collect::<Vec<_>>(),
            vec![
                (WorkshopId(100), Some("Dep 100"), true),
                (WorkshopId(200), None, true),
                (WorkshopId(300), Some("Dep 300"), false),
            ]
        );
        assert_eq!(
            found[0]
                .record
                .dependencies
                .iter()
                .map(|d| d.workshop_id)
                .collect::<Vec<_>>(),
            vec![WorkshopId(150)]
        );

        let collection = repo.get_collection(WorkshopId(30)).unwrap().unwrap();
        assert_eq!(
            collection
                .items
                .iter()
                .map(|it| it.workshop_id)
                .collect::<Vec<_>>(),
            vec![WorkshopId(20), WorkshopId(10)]
        );
    }
}
