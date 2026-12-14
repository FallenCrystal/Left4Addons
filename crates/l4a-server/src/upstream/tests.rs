use super::auth::{ActiveFlowHandle, SteamLoginConfirmation};
use super::mapping::{build_query_files_proto, details_to_record, map_detail};
use super::wire::{
    decode_response_lossy, RawServiceMethodRequest, RawServiceMethodResponse,
    GET_DETAILS_RESPONSE_SCHEMA, GET_PLAYER_LINK_DETAILS_RESPONSE_SCHEMA,
    QUERY_FILES_RESPONSE_SCHEMA,
};
use super::*;
use crate::config::{CatalogConfig, CatalogConfigStore};
use bytes::BytesMut;
use l4a_protocol::{SteamAuthFlowKind, SteamAuthFlowState, SteamAuthMode, SteamConnectionState};
use std::sync::Arc;
use steam_vent::auth::{
    AuthConfirmationHandler, ConfirmationAction, UserProvidedAuthConfirmationHandler,
};
use steam_vent::{EResult, NetMessageHeader, NetworkError, RawNetMessage};
use steam_vent_proto_common::{
    protobuf::{CodedOutputStream, EnumOrUnknown, Message, UnknownValueRef},
    MsgKindEnum,
};
use steam_vent_proto_steam::enums_clientserver::EMsg;
use steam_vent_proto_steam::steammessages_player_steamclient::CPlayer_GetPlayerLinkDetails_Response;
use steam_vent_proto_steam::steammessages_publishedfile_steamclient::{
    CPublishedFile_GetDetails_Response, CPublishedFile_QueryFiles_Request,
    CPublishedFile_QueryFiles_Response, PublishedFileDetails,
};

#[test]
fn successful_account_only_details_become_tombstones() {
    for visibility in [1, 2] {
        let details = PublishedFileDetails {
            publishedfileid: Some(42),
            result: Some(1),
            visibility: Some(visibility),
            title: Some("Account-visible title".into()),
            file_url: Some("https://example.test/private.vpk".into()),
            ..Default::default()
        };
        assert!(matches!(
            map_detail(&details, None, Utc::now()).map(|obs| obs.outcome),
            Some(WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: WorkshopId(42),
                ..
            })
        ));
    }
}

#[test]
fn transient_detail_errors_do_not_generate_tombstones() {
    for result in [EResult::Busy, EResult::Timeout, EResult::ServiceUnavailable] {
        let details = PublishedFileDetails {
            publishedfileid: Some(42),
            result: Some(result as u32),
            ..Default::default()
        };
        assert!(map_detail(&details, None, Utc::now()).is_none());
    }
}

#[test]
fn unlisted_details_are_available_by_id() {
    let details = PublishedFileDetails {
        publishedfileid: Some(42),
        result: Some(EResult::OK as u32),
        visibility: Some(3),
        ..Default::default()
    };
    let observation = map_detail(&details, None, Utc::now()).unwrap();
    assert!(!observation.listed);
    assert!(matches!(
        observation.outcome,
        WorkshopFetchOutcome::Found { .. }
    ));
}

#[tokio::test]
async fn app_only_confirmation_keeps_the_polling_action() {
    use steam_vent_proto_steam::steammessages_auth_steamclient::{
        CAuthentication_AllowedConfirmation, EAuthSessionGuardType,
    };
    let method = CAuthentication_AllowedConfirmation {
        confirmation_type: Some(EnumOrUnknown::new(
            EAuthSessionGuardType::k_EAuthSessionGuardType_DeviceConfirmation,
        )),
        ..Default::default()
    };
    let confirmation = SteamLoginConfirmation(UserProvidedAuthConfirmationHandler::new(
        tokio::io::empty(),
        tokio::io::sink(),
    ));
    assert!(matches!(
        confirmation.handle_confirmation(&[method.into()]).await,
        Some(ConfirmationAction::None)
    ));
}

#[tokio::test]
async fn replacing_a_pending_flow_aborts_its_task_and_blocks_stale_updates() {
    let steam = SteamCmClient::new(Arc::new(CatalogConfigStore::new(
        None,
        CatalogConfig::default(),
    )));
    let old = tokio::spawn(std::future::pending::<()>());
    let mut slot = steam.inner.auth_flow.lock().await;
    let previous = slot.begin();
    slot.active = Some(ActiveFlowHandle {
        status: SteamAuthFlowStatus {
            flow_id: "old-qr".into(),
            kind: SteamAuthFlowKind::Qr,
            state: SteamAuthFlowState::Authenticating,
            challenge_url: None,
            qr_svg: None,
            code_prompt: None,
            account_name: None,
            error: None,
            updated_at: Utc::now(),
        },
        abort_handle: Some(old.abort_handle()),
        code_writer: None,
    });
    let current = slot.begin();
    assert!(slot.ensure_current(current).is_ok());
    drop(slot);
    assert!(old.await.unwrap_err().is_cancelled());
    assert!(steam
        .inner
        .set_qr_challenge(previous, "https://example.test/old")
        .await
        .is_err());
}

#[tokio::test]
async fn cancelling_anonymous_switch_during_config_commit_clears_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.toml");
    let mut config = CatalogConfig::default();
    config.admin.password = "test-admin-password".into();
    config.steam.mode = SteamAuthMode::Account;
    config.steam.account_name = Some("fixture-account".into());
    config.steam.refresh_token = Some("fixture-token".into());
    let store = Arc::new(CatalogConfigStore::new(Some(path.clone()), config));
    let steam = SteamCmClient::new(store.clone());
    steam.inner.persona_cache.insert(1, "Fixture".into());

    let (locked, wait_for_lock) = tokio::sync::oneshot::channel();
    let (release, wait_for_release) = tokio::sync::oneshot::channel();
    let hold_config = tokio::task::spawn_blocking(move || {
        store.update(|_| {
            locked.send(()).unwrap();
            let _ = wait_for_release.blocking_recv();
        })
    });
    wait_for_lock.await.unwrap();
    let client = steam.clone();
    let switch = tokio::spawn(async move { client.switch_anonymous_impl().await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while steam.inner.connection.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    switch.abort();
    assert!(switch.await.unwrap_err().is_cancelled());
    release.send(()).unwrap();
    hold_config.await.unwrap().unwrap();

    let status = tokio::time::timeout(Duration::from_secs(5), steam.inner.status())
        .await
        .unwrap();
    assert_eq!(
        (status.mode, status.connection_state),
        (SteamAuthMode::Anonymous, SteamConnectionState::Disconnected)
    );
    assert!(status.account_name.is_none());
    assert_eq!(steam.inner.connection.lock().await.generation, 1);
    assert!(
        !steam.inner.persona_cache.contains_key(&1) && steam.inner.persona_cache.entry_count() == 0
    );
    let (disk, _) = CatalogConfig::load_or_init(&path).unwrap();
    assert_eq!(disk.steam.mode, SteamAuthMode::Anonymous);
    assert!(disk.steam.account_name.is_none() && disk.steam.refresh_token.is_none());
}

#[test]
fn build_search_files_proto_omits_creator_appid_and_serializes_target() {
    let req = SteamSearchRequest {
        query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        file_type: MATCHING_FILE_TYPE_ITEMS,
        page: 2,
        num_per_page: 24,
        search_text: Some("Early Days".to_string()),
        required_tags: vec!["Campaigns".to_string()],
        language: 6,
        days: Some(7),
        search_text_target: Some(SteamSearchTarget::Title),
    };
    let proto = build_search_files_proto(550, &req);
    assert_eq!(
        (
            proto.appid,
            proto.creator_appid,
            proto.query_type,
            proto.filetype,
            proto.page,
            proto.numperpage
        ),
        (
            Some(550),
            None,
            Some(QUERY_TYPE_RANKED_BY_TEXT_SEARCH),
            Some(MATCHING_FILE_TYPE_ITEMS),
            Some(2),
            Some(24)
        )
    );
    assert_eq!(
        (
            proto.search_text.as_deref(),
            proto.language,
            proto.days,
            proto.return_short_description,
            proto.return_details
        ),
        (
            Some("Early Days"),
            Some(6),
            Some(7),
            Some(false),
            Some(true)
        )
    );
    assert_eq!(proto.requiredtags, vec!["Campaigns".to_string()]);

    let decoded =
        CPublishedFile_QueryFiles_Request::parse_from_bytes(&proto.write_to_bytes().unwrap())
            .unwrap();
    assert_eq!(
        decoded
            .special_fields
            .unknown_fields()
            .get(PROTO_FIELD_SEARCH_TEXT_TARGET)
            .and_then(|v| match v {
                UnknownValueRef::Varint(val) => Some(val),
                _ => None,
            }),
        Some(SteamSearchTarget::Title as u64)
    );

    let default_target_proto = build_search_files_proto(
        550,
        &SteamSearchRequest {
            search_text_target: Some(SteamSearchTarget::All),
            ..req
        },
    );
    assert!(default_target_proto
        .special_fields
        .unknown_fields()
        .get(PROTO_FIELD_SEARCH_TEXT_TARGET)
        .is_none());
}

#[test]
fn details_to_record_prefers_canonical_tags_over_localized_display_names() {
    use steam_vent_proto_steam::steammessages_publishedfile_steamclient::published_file_details::Tag;
    let details = PublishedFileDetails {
        publishedfileid: Some(9001),
        title: Some("Localized Map".into()),
        tags: vec![
            Tag {
                tag: Some("Campaigns".into()),
                display_name: Some("战役".into()),
                ..Default::default()
            },
            Tag {
                tag: Some("   ".into()),
                display_name: Some("Co-op".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(
        details_to_record(WorkshopId(9001), &details, None, Utc::now()).tags,
        vec!["Campaigns", "Co-op"]
    );
}

#[test]
fn map_detail_normalizes_zero_consumer_appid_and_blank_file_description() {
    let stub = PublishedFileDetails {
        publishedfileid: Some(9002),
        result: Some(9),
        consumer_appid: Some(0),
        ..Default::default()
    };
    let obs = map_detail(&stub, None, Utc::now()).expect("FileNotFound should map to Removed");
    assert_eq!(obs.consumer_appid, None);
    assert!(matches!(obs.outcome, WorkshopFetchOutcome::Removed { .. }));

    let active = PublishedFileDetails {
        publishedfileid: Some(9003),
        result: Some(1),
        visibility: Some(0),
        consumer_appid: Some(550),
        title: Some("Short Desc Map".into()),
        file_description: Some("   ".into()),
        short_description: Some("Fallback summary".into()),
        ..Default::default()
    };
    let obs = map_detail(&active, None, Utc::now()).unwrap();
    assert_eq!(obs.consumer_appid, Some(550));
    match obs.outcome {
        WorkshopFetchOutcome::Found { item } => {
            assert_eq!(item.description.as_deref(), Some("Fallback summary"))
        }
        other => panic!("expected Found, got {other:?}"),
    }
}

fn write_wire(
    out: &mut Vec<u8>,
    tag: u32,
    write: impl FnOnce(&mut CodedOutputStream<'_>) -> steam_vent_proto_common::protobuf::Result<()>,
) {
    let mut os = CodedOutputStream::vec(out);
    os.write_raw_varint32(tag).unwrap();
    write(&mut os).unwrap();
    os.flush().unwrap();
}

fn wire_varint(out: &mut Vec<u8>, field_number: u32, value: u64) {
    write_wire(out, field_number << 3, |os| os.write_raw_varint64(value));
}

fn wire_fixed64(out: &mut Vec<u8>, field_number: u32, value: u64) {
    write_wire(out, (field_number << 3) | 1, |os| {
        os.write_raw_little_endian64(value)
    });
}

fn wire_bytes(out: &mut Vec<u8>, field_number: u32, bytes: &[u8]) {
    write_wire(out, (field_number << 3) | 2, |os| {
        os.write_bytes_no_tag(bytes)
    });
}

#[test]
fn build_query_files_proto_requests_full_description_and_normalizes_cursor() {
    let proto = build_query_files_proto(
        550,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "   ",
        500,
    );
    assert_eq!(
        (
            proto.appid,
            proto.cursor.as_deref(),
            proto.numperpage,
            proto.return_short_description,
            proto.return_details
        ),
        (Some(550), Some("*"), Some(100), Some(false), Some(true))
    );

    let paged = build_query_files_proto(
        550,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "  AoIIPw==  ",
        0,
    );
    assert_eq!(
        (paged.cursor.as_deref(), paged.numperpage),
        (Some("AoIIPw=="), Some(1))
    );
}

#[test]
fn decode_query_files_response_recovers_invalid_utf8_in_top_and_nested_fields() {
    let clean_item = PublishedFileDetails {
        result: Some(1),
        publishedfileid: Some(10001),
        title: Some("正常中文战役".into()),
        file_url: Some("https://cdn.example.test/clean.vpk".into()),
        ..Default::default()
    };

    let mut dirty_item = Vec::new();
    wire_varint(&mut dirty_item, 1, 1);
    wire_varint(&mut dirty_item, 2, 10002);
    wire_fixed64(&mut dirty_item, 3, 76561198000000001);
    wire_bytes(&mut dirty_item, 7, b"legacy_\xff_path.vpk");
    wire_varint(&mut dirty_item, 8, 4096);
    wire_bytes(&mut dirty_item, 10, b"https://cdn.example.test/dirty.vpk");
    wire_bytes(
        &mut dirty_item,
        16,
        &[("求生之路".as_bytes()), &[0xFF, b'!']].concat(),
    );
    wire_bytes(
        &mut dirty_item,
        18,
        &[("简介前缀".as_bytes()), &[0xE4, 0xB8]].concat(),
    );
    wire_bytes(&mut dirty_item, 17, b"full desc \x80 tail");

    let mut preview = Vec::new();
    wire_varint(&mut preview, 1, 77);
    wire_bytes(&mut preview, 3, b"https://cdn.example.test/p.jpg");
    wire_bytes(&mut preview, 5, b"shot_\xfe.jpg");
    wire_bytes(&mut dirty_item, 51, &preview);

    let mut tag = Vec::new();
    wire_bytes(&mut tag, 1, b"Campaigns\xff");
    wire_bytes(&mut tag, 3, b"\xe4\xb8");
    wire_bytes(&mut dirty_item, 52, &tag);

    let mut kvtag = Vec::new();
    wire_bytes(&mut kvtag, 1, b"k\x80");
    wire_bytes(&mut kvtag, 2, b"v\xff");
    wire_bytes(&mut dirty_item, 54, &kvtag);

    let mut snapshot = Vec::new();
    wire_varint(&mut snapshot, 1, 1700000000);
    wire_bytes(&mut snapshot, 2, b"branch_\xff");
    wire_bytes(&mut dirty_item, 75, &snapshot);

    let unknown_raw = [0xFF, 0x00, 0xFE, 0x80];
    wire_bytes(&mut dirty_item, 99, &unknown_raw);

    let mut response_bytes = Vec::new();
    wire_varint(&mut response_bytes, 1, 2);
    wire_bytes(
        &mut response_bytes,
        2,
        &clean_item.write_to_bytes().unwrap(),
    );
    wire_bytes(&mut response_bytes, 2, &dirty_item);
    wire_bytes(&mut response_bytes, 3, b"AoIIPw==");

    let strict_err =
        CPublishedFile_QueryFiles_Response::parse_from_bytes(&response_bytes).unwrap_err();
    assert!(
        strict_err.to_string().contains("Invalid UTF-8 sequence"),
        "unexpected strict error: {strict_err}"
    );

    let decoded: CPublishedFile_QueryFiles_Response = decode_response_lossy(
        "PublishedFile.QueryFiles#1",
        &response_bytes,
        QUERY_FILES_RESPONSE_SCHEMA,
    )
    .unwrap();
    assert_eq!(
        (
            decoded.total,
            decoded.next_cursor.as_deref(),
            decoded.publishedfiledetails.len()
        ),
        (Some(2), Some("AoIIPw=="), 2)
    );
    assert_eq!(
        (
            decoded.publishedfiledetails[0].publishedfileid,
            decoded.publishedfiledetails[0].title.as_deref()
        ),
        (Some(10001), Some("正常中文战役"))
    );

    let rec = &decoded.publishedfiledetails[1];
    assert_eq!(
        (rec.publishedfileid, rec.creator, rec.file_size),
        (Some(10002), Some(76561198000000001), Some(4096))
    );
    assert_eq!(
        rec.file_url.as_deref(),
        Some("https://cdn.example.test/dirty.vpk")
    );
    assert_eq!(rec.filename.as_deref(), Some("legacy_\u{FFFD}_path.vpk"));
    assert_eq!(rec.title.as_deref(), Some("求生之路\u{FFFD}!"));
    assert_eq!(rec.short_description.as_deref(), Some("简介前缀\u{FFFD}"));
    assert_eq!(
        rec.file_description.as_deref(),
        Some("full desc \u{FFFD} tail")
    );
    assert_eq!(
        rec.previews[0].filename.as_deref(),
        Some("shot_\u{FFFD}.jpg")
    );
    assert_eq!(
        (
            rec.tags[0].tag.as_deref(),
            rec.tags[0].display_name.as_deref()
        ),
        (Some("Campaigns\u{FFFD}"), Some("\u{FFFD}"))
    );
    assert_eq!(
        (rec.kvtags[0].key.as_deref(), rec.kvtags[0].value.as_deref()),
        (Some("k\u{FFFD}"), Some("v\u{FFFD}"))
    );
    assert_eq!(
        rec.author_snapshots[0].game_branch_min.as_deref(),
        Some("branch_\u{FFFD}")
    );
    assert_eq!(
        rec.special_fields.unknown_fields().get(99),
        Some(UnknownValueRef::LengthDelimited(&unknown_raw))
    );
}

#[test]
fn decode_get_details_response_recovers_invalid_utf8_without_losing_batch() {
    let mut dirty = Vec::new();
    wire_varint(&mut dirty, 1, 1);
    wire_varint(&mut dirty, 2, 20001);
    wire_varint(&mut dirty, 28, 1);
    wire_bytes(&mut dirty, 29, b"DMCA \xff notice");
    wire_bytes(&mut dirty, 58, b"meta\xfe");

    let clean = PublishedFileDetails {
        result: Some(1),
        publishedfileid: Some(20002),
        title: Some("Clean Mod".into()),
        ..Default::default()
    };
    let mut response_bytes = Vec::new();
    wire_bytes(&mut response_bytes, 1, &dirty);
    wire_bytes(&mut response_bytes, 1, &clean.write_to_bytes().unwrap());

    assert!(CPublishedFile_GetDetails_Response::parse_from_bytes(&response_bytes).is_err());
    let decoded: CPublishedFile_GetDetails_Response = decode_response_lossy(
        "PublishedFile.GetDetails#1",
        &response_bytes,
        GET_DETAILS_RESPONSE_SCHEMA,
    )
    .unwrap();
    assert_eq!(decoded.publishedfiledetails.len(), 2);
    assert_eq!(
        decoded.publishedfiledetails[0].ban_reason.as_deref(),
        Some("DMCA \u{FFFD} notice")
    );
    assert_eq!(
        decoded.publishedfiledetails[0].metadata.as_deref(),
        Some("meta\u{FFFD}")
    );
    assert_eq!(decoded.publishedfiledetails[1].publishedfileid, Some(20002));
}

#[test]
fn decode_player_link_details_preserves_binary_avatar_digest_while_sanitizing_strings() {
    let avatar_digest = vec![0xFF, 0xFE, 0x80, 0x01, 0x02, 0xC3, 0x28];
    let mut public_data = Vec::new();
    wire_fixed64(&mut public_data, 1, 76561198000000042);
    wire_bytes(&mut public_data, 9, &avatar_digest);
    wire_bytes(&mut public_data, 10, b"Player\xffName");

    let mut private_data = Vec::new();
    wire_bytes(&mut private_data, 8, b"L4D2 \xfe Lobby");

    let mut account = Vec::new();
    wire_bytes(&mut account, 1, &public_data);
    wire_bytes(&mut account, 2, &private_data);

    let mut response_bytes = Vec::new();
    wire_bytes(&mut response_bytes, 1, &account);

    assert!(CPlayer_GetPlayerLinkDetails_Response::parse_from_bytes(&response_bytes).is_err());
    let decoded: CPlayer_GetPlayerLinkDetails_Response = decode_response_lossy(
        "Player.GetPlayerLinkDetails#1",
        &response_bytes,
        GET_PLAYER_LINK_DETAILS_RESPONSE_SCHEMA,
    )
    .unwrap();
    assert_eq!(decoded.accounts.len(), 1);
    let acc = &decoded.accounts[0];
    assert_eq!(acc.public_data.steamid(), 76561198000000042);
    assert_eq!(
        acc.public_data.sha_digest_avatar.as_deref(),
        Some(avatar_digest.as_slice())
    );
    assert_eq!(
        acc.public_data.persona_name.as_deref(),
        Some("Player\u{FFFD}Name")
    );
    assert_eq!(
        acc.private_data.game_extra_info.as_deref(),
        Some("L4D2 \u{FFFD} Lobby")
    );
}

#[test]
fn decode_response_lossy_still_rejects_structurally_corrupt_payload() {
    for corrupt in [
        vec![0x1A, 50, b'a', b'b'],
        vec![0x08, 0x80],
        vec![0x1A, 3, b'a', 0xFF, b'b', 0x1A, 50, b'x', b'y'],
    ] {
        let err = decode_response_lossy::<CPublishedFile_QueryFiles_Response>(
            "PublishedFile.QueryFiles#1",
            &corrupt,
            QUERY_FILES_RESPONSE_SCHEMA,
        )
        .unwrap_err();
        assert!(matches!(err, NetworkError::MalformedBody(_)));
    }
}

#[test]
fn raw_service_method_roundtrips_through_steam_vent_raw_net_message() {
    let req = build_query_files_proto(550, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, 0, "*", 50);
    let raw_req =
        RawNetMessage::from_message(NetMessageHeader::default(), RawServiceMethodRequest(req))
            .unwrap();
    assert_eq!(raw_req.kind, EMsg::k_EMsgServiceMethodCallFromClient);
    assert!(raw_req.is_protobuf);
    assert_eq!(
        raw_req.header.target_job_name.as_deref(),
        Some("PublishedFile.QueryFiles#1")
    );

    let mut dirty_item = Vec::new();
    wire_varint(&mut dirty_item, 1, 1);
    wire_varint(&mut dirty_item, 2, 30001);
    wire_bytes(&mut dirty_item, 16, b"Broken\xffTitle");
    let mut body = Vec::new();
    wire_varint(&mut body, 1, 1);
    wire_bytes(&mut body, 2, &dirty_item);

    let build_frame = |eresult: u64| {
        let mut frame = Vec::new();
        frame.extend_from_slice(
            &EMsg::k_EMsgServiceMethodResponse
                .encode_kind(true)
                .to_le_bytes(),
        );
        let mut proto_hdr = Vec::new();
        wire_bytes(&mut proto_hdr, 12, b"PublishedFile.QueryFiles#1");
        wire_varint(&mut proto_hdr, 13, eresult);
        frame.extend_from_slice(&(proto_hdr.len() as u32).to_le_bytes());
        frame.extend_from_slice(&proto_hdr);
        frame.extend_from_slice(&body);
        frame
    };

    let parsed_raw = RawNetMessage::read(build_frame(EResult::OK as u64)).unwrap();
    assert_eq!(parsed_raw.kind, EMsg::k_EMsgServiceMethodResponse);
    assert_eq!(parsed_raw.kind.value(), 147);
    let decoded = parsed_raw
        .into_message::<RawServiceMethodResponse>()
        .unwrap()
        .into_response::<CPublishedFile_QueryFiles_Request>(QUERY_FILES_RESPONSE_SCHEMA)
        .unwrap();
    assert_eq!(decoded.publishedfiledetails.len(), 1);
    assert_eq!(
        decoded.publishedfiledetails[0].title.as_deref(),
        Some("Broken\u{FFFD}Title")
    );

    let api_err = RawNetMessage::read(build_frame(EResult::Fail as u64))
        .unwrap()
        .into_message::<RawServiceMethodResponse>()
        .unwrap_err();
    assert!(matches!(api_err, NetworkError::ApiError(EResult::Fail)));

    let mismatch = RawServiceMethodResponse {
        job_name: "PublishedFile.GetDetails#1".into(),
        body: BytesMut::from(body.as_slice()),
    }
    .into_response::<CPublishedFile_QueryFiles_Request>(QUERY_FILES_RESPONSE_SCHEMA)
    .unwrap_err();
    assert!(matches!(
        mismatch,
        NetworkError::DifferentServiceMethod("PublishedFile.QueryFiles#1", _)
    ));
}
