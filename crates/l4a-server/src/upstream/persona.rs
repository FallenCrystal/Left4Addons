use super::cm_client::SteamCmInner;
use super::mapping::{can_resolve_by_id, map_detail};
use super::wire::{service_method_lossy, GET_PLAYER_LINK_DETAILS_RESPONSE_SCHEMA};
use super::WorkshopObservation;
use chrono::{DateTime, Utc};
use l4a_protocol::SteamAuthMode;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use steam_vent::Connection;
use steam_vent_proto_steam::steammessages_player_steamclient::CPlayer_GetPlayerLinkDetails_Request;
use steam_vent_proto_steam::steammessages_publishedfile_steamclient::PublishedFileDetails;

pub(super) const MAX_PERSONA_CACHE_ENTRIES: u64 = 10_000;
const SEARCH_PERSONA_TIMEOUT: Duration = Duration::from_secs(1);

impl SteamCmInner {
    async fn resolve_persona_names(&self, conn: &Connection, steam_ids: &[u64]) {
        if self.config_store.get().steam.mode != SteamAuthMode::Account || steam_ids.is_empty() {
            return;
        }
        let missing: Vec<u64> = {
            let mut seen = HashSet::with_capacity(steam_ids.len());
            steam_ids
                .iter()
                .copied()
                .filter(|id| *id > 0 && !self.persona_cache.contains_key(id) && seen.insert(*id))
                .collect()
        };
        if missing.is_empty() {
            return;
        }

        for chunk in missing.chunks(50) {
            let req = CPlayer_GetPlayerLinkDetails_Request {
                steamids: chunk.to_vec(),
                ..Default::default()
            };
            if let Ok(resp) =
                service_method_lossy(conn, req, GET_PLAYER_LINK_DETAILS_RESPONSE_SCHEMA).await
            {
                for acc in resp.accounts {
                    let sid = acc.public_data.steamid();
                    if let Some(ref name) = acc.public_data.persona_name {
                        let trimmed = name.trim();
                        if sid > 0 && !trimmed.is_empty() {
                            self.persona_cache.insert(sid, trimmed.to_string());
                        }
                    }
                }
            }
        }
    }

    pub(super) async fn map_details(
        &self,
        conn: &Connection,
        details: &[PublishedFileDetails],
        observed_at: DateTime<Utc>,
    ) -> Vec<WorkshopObservation> {
        self.resolve_persona_names(conn, &detail_creator_ids(details))
            .await;
        self.map_cached_details(details, observed_at)
    }

    pub(super) fn map_cached_details(
        &self,
        details: &[PublishedFileDetails],
        observed_at: DateTime<Utc>,
    ) -> Vec<WorkshopObservation> {
        details
            .iter()
            .filter_map(|d| {
                let creator_name = d.creator.and_then(|cid| self.persona_cache.get(&cid));
                map_detail(d, creator_name, observed_at)
            })
            .collect()
    }

    pub(super) fn enrich_search_personas(
        self: &Arc<Self>,
        conn: Connection,
        details: &[PublishedFileDetails],
    ) {
        if self.config_store.get().steam.mode != SteamAuthMode::Account {
            return;
        }
        let creators = detail_creator_ids(details);
        if creators.is_empty() {
            return;
        }
        let Ok(persona_permit) = self.search_persona_gate.clone().try_acquire_owned() else {
            return;
        };
        // Only enrich when the connection has spare capacity for both enrichment and primary RPCs.
        let Ok(mut spare) = self.request_gate.clone().try_acquire_many_owned(2) else {
            return;
        };
        let request_permit = spare.split(1).expect("two spare permits acquired");
        drop(spare);
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            let _permits = (persona_permit, request_permit);
            let _ = tokio::time::timeout(
                SEARCH_PERSONA_TIMEOUT,
                inner.resolve_persona_names(&conn, &creators),
            )
            .await;
        });
    }
}

fn detail_creator_ids(details: &[PublishedFileDetails]) -> Vec<u64> {
    details
        .iter()
        .filter(|d| d.result == Some(1) && !d.banned.unwrap_or(false) && can_resolve_by_id(d))
        .filter_map(|d| d.creator.filter(|c| *c > 0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CatalogConfig, CatalogConfigStore};
    use crate::upstream::cm_client::SteamCmClient;
    use l4a_protocol::WorkshopFetchOutcome;

    #[tokio::test]
    async fn search_can_map_details_with_partial_persona_cache_in_account_mode() {
        let mut config = CatalogConfig::default();
        config.steam.mode = SteamAuthMode::Account;
        let client = SteamCmClient::new(Arc::new(CatalogConfigStore::new(None, config)));
        client
            .inner
            .persona_cache
            .insert(11, "Cached creator".into());
        let details = [11, 22].map(|creator| PublishedFileDetails {
            publishedfileid: Some(creator),
            result: Some(1),
            visibility: Some(0),
            creator: Some(creator),
            ..Default::default()
        });

        let outcomes = client.inner.map_cached_details(&details, Utc::now());
        assert_eq!(outcomes.len(), 2);
        for (outcome, expected) in outcomes.into_iter().zip([Some("Cached creator"), None]) {
            let WorkshopFetchOutcome::Found { item } = outcome.outcome else {
                panic!("expected an active search hit");
            };
            assert_eq!(item.creator_name.as_deref(), expected);
        }
    }

    #[test]
    fn persona_cache_bounds_capacity_and_retains_hot_entries() {
        let client = SteamCmClient::new(Arc::new(CatalogConfigStore::new(
            None,
            CatalogConfig::default(),
        )));
        client.inner.persona_cache.insert(1, "Hot Creator".into());
        for _ in 0..8 {
            assert_eq!(
                client.inner.persona_cache.get(&1).as_deref(),
                Some("Hot Creator")
            );
        }
        for id in 2..=(MAX_PERSONA_CACHE_ENTRIES + 500) {
            client
                .inner
                .persona_cache
                .insert(id, format!("Creator {id}"));
        }
        client.inner.persona_cache.run_pending_tasks();
        assert!(client.inner.persona_cache.entry_count() <= MAX_PERSONA_CACHE_ENTRIES);
        assert_eq!(
            client.inner.persona_cache.get(&1).as_deref(),
            Some("Hot Creator")
        );
    }
}
