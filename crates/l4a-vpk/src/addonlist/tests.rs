use super::encoding::{
    decode_addonlist_bytes_with_codec, decode_with_encoding_rs_strict, AnsiCodec,
};
use super::*;
use std::fs;
use std::io;

struct TestAnsiCodec {
    encoding: &'static encoding_rs::Encoding,
    non_utf8: bool,
    single_byte: bool,
}

impl AnsiCodec for TestAnsiCodec {
    fn is_non_utf8(&self) -> bool {
        self.non_utf8
    }

    fn is_single_byte(&self) -> bool {
        self.single_byte
    }

    fn decode_strict(&self, bytes: &[u8]) -> Option<String> {
        decode_with_encoding_rs_strict(self.encoding, bytes)
    }

    fn encode_strict(&self, text: &str) -> Option<Vec<u8>> {
        if !self.non_utf8 {
            return Some(text.as_bytes().to_vec());
        }
        let (encoded, _, had_unmappable) = self.encoding.encode(text);
        if had_unmappable {
            None
        } else {
            Some(encoded.into_owned())
        }
    }
}

#[cfg(windows)]
#[test]
fn addonlist_keeps_a_durable_backup_when_write_and_restore_fail() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("addonlist.txt");
    let original = b"\"AddonList\"\n{\n\t\"skin.vpk\" \"0\"\n}\n";
    let updated = b"\"AddonList\"\n{\n\t\"skin.vpk\" \"1\"\n}\n";
    fs::write(&path, original).unwrap();
    let backups = || {
        fs::read_dir(root.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("addonlist.txt.l4a-backup-")
            })
            .collect::<Vec<_>>()
    };
    let error = AddonListFile::write_with_recovery_copy(&path, original, updated, |content| {
        let copies = backups();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(&copies[0]).unwrap(), original);
        fs::write(&path, &content[..10])?;
        Err(io::Error::other("injected write failure"))
    })
    .unwrap_err();
    let retained = backups();
    assert_eq!(retained.len(), 1);
    assert!(error
        .to_string()
        .contains(retained[0].to_string_lossy().as_ref()));
    assert_eq!(fs::read(&retained[0]).unwrap(), original);
    let partial = fs::read(&path).unwrap();
    assert_ne!(partial.as_slice(), original.as_slice());

    let updated_str = std::str::from_utf8(updated).unwrap();
    AddonListFile::parse(updated_str)
        .write_if_unchanged(&path, Some(&partial))
        .unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        AddonListFile::parse(updated_str).serialize()
    );
    assert_eq!(backups(), retained);
}

#[cfg(windows)]
#[test]
fn checked_addonlist_write_defers_to_an_open_game_writer() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("addonlist.txt");
    let original = "\"AddonList\"\n{\n\t\"skin.vpk\" \"1\"\n}\n";
    let saved_by_game = "\"AddonList\"\n{\n\t\"skin.vpk\" \"0\"\n}\n";
    fs::write(&path, original).unwrap();
    let game_writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
    let stale = AddonListFile::parse(original);

    let error = stale
        .write_if_unchanged(&path, Some(original.as_bytes()))
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(32));
    fs::write(&path, saved_by_game).unwrap();
    drop(game_writer);

    assert!(stale
        .write_if_unchanged(&path, Some(original.as_bytes()))
        .is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), saved_by_game);
}

#[cfg(windows)]
#[test]
fn win32_acp_addonlist_roundtrip_and_locked_write() {
    use super::encoding::Win32AcpCodec;
    let codec = Win32AcpCodec;
    if !codec.is_non_utf8() {
        return;
    }
    let Some((sample, encoded)) = [
        "求生之路.vpk",
        "accenté.vpk",
        "表.vpk",
        "한글.vpk",
        "мод.vpk",
    ]
    .into_iter()
    .find_map(|candidate| {
        let bytes = codec.encode_strict(candidate)?;
        std::str::from_utf8(&bytes)
            .is_err()
            .then_some((candidate, bytes))
    }) else {
        return;
    };

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("addonlist.txt");
    let mut initial = Vec::new();
    initial.extend_from_slice(b"\"AddonList\"\n{\n\t\"");
    initial.extend_from_slice(&encoded);
    initial.extend_from_slice(b"\"\t\t\"0\"\n}\n");
    fs::write(&path, &initial).unwrap();

    let source = AddonListFile::read_source(&path).unwrap().unwrap();
    let mut list = AddonListFile::parse(&source.text);
    assert_eq!(list.entries, vec![(sample.to_string(), false)]);

    list.reconcile_vpks(&[sample.to_string(), "extra.vpk".to_string()], &[]);
    list.write_if_unchanged(&path, Some(&source.raw_bytes))
        .unwrap();

    let written = fs::read(&path).unwrap();
    assert!(
        written
            .windows(encoded.len())
            .any(|w| w == encoded.as_slice()),
        "Windows locked write must persist CP_ACP key bytes"
    );
    let reloaded = AddonListFile::read(&path).unwrap();
    assert_eq!(
        reloaded.entries,
        vec![(sample.to_string(), false), ("extra.vpk".to_string(), true),]
    );
}

#[test]
fn syncing_non_utf8_addonlist_preserves_the_original_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("addonlist.txt");
    let original = b"\"AddonList\"\n{\n\t\"corrupt\x00.vpk\" \"0\"\n\t\"unchecked.vpk\" \"0\"\n}\n";
    fs::write(&path, original).unwrap();

    let result = AddonListFile::sync_file(&path, &["unchecked.vpk".to_string()]);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&path).unwrap(), original);

    for invalid in [
        b"\xff".as_slice(),
        b"\xff\xfe".as_slice(),
        b"\xff\xfe\x00".as_slice(),
        b"\xff\xfe\x00\xd8".as_slice(),
    ] {
        fs::write(&path, invalid).unwrap();
        let err = AddonListFile::sync_file(&path, &["unchecked.vpk".to_string()]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&path).unwrap(), invalid);
    }
}

#[cfg(not(windows))]
#[test]
fn syncing_unverified_legacy_bytes_without_disk_match_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("addonlist.txt");
    let original = b"\"AddonList\"\n{\n\t\"accent\xe9.vpk\" \"0\"\n\t\"unchecked.vpk\" \"0\"\n}\n";
    fs::write(&path, original).unwrap();

    let result = AddonListFile::sync_file(&path, &["unchecked.vpk".to_string()]);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn gbk_acp_roundtrip_handles_cjk_accidental_utf8_mixed_lines_and_unmappable_fallback() {
    let gbk_codec = TestAnsiCodec {
        encoding: encoding_rs::GBK,
        non_utf8: true,
        single_byte: false,
    };
    let (gbk_raw, _, had_unmappable) = encoding_rs::GBK.encode(
        "\"AddonList\"\n{\n\t\"求生之路.vpk\"\t\t\"1\"\n\t\"中文皮肤.vpk\"\t\t\"0\"\n\t\"猫.vpk\"\t\t\"0\"\n\t\"未解包目录\"\t\t\"0\"\n}\n",
    );
    assert!(!had_unmappable);
    assert!(std::str::from_utf8(&gbk_raw).is_err());

    let decoded = decode_addonlist_bytes_with_codec(&gbk_raw, &gbk_codec, &|key| {
        matches!(
            key,
            "求生之路.vpk" | "中文皮肤.vpk" | "猫.vpk" | "未解包目录"
        )
    })
    .unwrap();
    let mut parsed = AddonListFile::parse(&decoded);
    assert_eq!(
        parsed.entries,
        vec![
            ("求生之路.vpk".to_string(), true),
            ("中文皮肤.vpk".to_string(), false),
            ("猫.vpk".to_string(), false),
            ("未解包目录".to_string(), false),
        ]
    );

    // Add an emoji filename not representable in GBK: GBK keys stay GBK, emoji falls back to UTF-8.
    parsed.reconcile_vpks(
        &[
            "求生之路.vpk".to_string(),
            "中文皮肤.vpk".to_string(),
            "猫.vpk".to_string(),
            "🔥.vpk".to_string(),
        ],
        &[],
    );
    let serialized = parsed.serialize_with_codec(&gbk_codec);
    let (expected_gbk_key, _, _) = encoding_rs::GBK.encode("求生之路.vpk");
    assert!(
        serialized
            .windows(expected_gbk_key.len())
            .any(|w| w == expected_gbk_key.as_ref()),
        "GBK ACP serialization must write native GBK bytes for L4D2"
    );
    assert!(
        serialized
            .windows("🔥.vpk".len())
            .any(|w| w == "🔥.vpk".as_bytes()),
        "Unmappable Unicode characters must fall back to UTF-8 instead of '?' placeholders"
    );
    let round_trip = decode_addonlist_bytes_with_codec(&serialized, &gbk_codec, &|key| {
        matches!(
            key,
            "求生之路.vpk" | "中文皮肤.vpk" | "猫.vpk" | "未解包目录" | "🔥.vpk"
        )
    })
    .unwrap();
    assert_eq!(AddonListFile::parse(&round_trip), parsed);

    // GBK `猫.vpk` alone (`C3 A8 2E 76 70 6B`) is accidentally valid UTF-8 (`è.vpk`):
    // disk probe must disambiguate it back to `猫.vpk`!
    let (cat_only_gbk, _, _) =
        encoding_rs::GBK.encode("\"AddonList\"\n{\n\t\"猫.vpk\"\t\t\"0\"\n}\n");
    assert!(std::str::from_utf8(&cat_only_gbk).is_ok());
    let cat_decoded =
        decode_addonlist_bytes_with_codec(&cat_only_gbk, &gbk_codec, &|key| key == "猫.vpk")
            .unwrap();
    assert_eq!(
        AddonListFile::parse(&cat_decoded).entries,
        vec![("猫.vpk".to_string(), false)]
    );

    // Mixed UTF-8 odd-length CJK line (`中.vpk`, invalid in GBK!) + GBK line (`求生之路.vpk`).
    let mut mixed = Vec::new();
    mixed.extend_from_slice(b"\"AddonList\"\n{\n\t\"");
    mixed.extend_from_slice("中.vpk".as_bytes());
    mixed.extend_from_slice(b"\"\t\t\"1\"\n\t\"");
    mixed.extend_from_slice(&expected_gbk_key);
    mixed.extend_from_slice(b"\"\t\t\"0\"\n}\n");
    let mixed_decoded = decode_addonlist_bytes_with_codec(&mixed, &gbk_codec, &|_| false).unwrap();
    assert_eq!(
        AddonListFile::parse(&mixed_decoded).entries,
        vec![
            ("中.vpk".to_string(), true),
            ("求生之路.vpk".to_string(), false),
        ]
    );
}

#[test]
fn shift_jis_trail_backslash_and_cp1252_legacy_decoding_work_without_corruption() {
    let sjis_codec = TestAnsiCodec {
        encoding: encoding_rs::SHIFT_JIS,
        non_utf8: true,
        single_byte: false,
    };
    // `表` in Shift_JIS is `0x95 0x5C` (trail byte is ASCII `\`).
    let (sjis_raw, _, had_unmappable) =
        encoding_rs::SHIFT_JIS.encode("\"AddonList\"\n{\n\t\"workshop\\表.vpk\"\t\t\"0\"\n}\n");
    assert!(!had_unmappable);
    let sjis_decoded =
        decode_addonlist_bytes_with_codec(&sjis_raw, &sjis_codec, &|_| false).unwrap();
    let sjis_parsed = AddonListFile::parse(&sjis_decoded);
    assert_eq!(
        sjis_parsed.entries,
        vec![("workshop\\表.vpk".to_string(), false)]
    );
    let sjis_out = sjis_parsed.serialize_with_codec(&sjis_codec);
    assert_eq!(sjis_out, sjis_raw.as_ref());

    // Single-byte CP1252 codec: `accent\xe9.vpk` decodes cleanly, `b"\xff"` still fails closed,
    // and a GBK file on a CP1252 machine resolves via disk-verified legacy fallback.
    let cp1252_codec = TestAnsiCodec {
        encoding: encoding_rs::WINDOWS_1252,
        non_utf8: true,
        single_byte: true,
    };
    let cp1252_raw =
        b"\"AddonList\"\n{\n\t\"accent\xe9.vpk\"\t\t\"0\"\n\t\"unchecked.vpk\"\t\t\"0\"\n}\n";
    let cp1252_decoded =
        decode_addonlist_bytes_with_codec(cp1252_raw, &cp1252_codec, &|_| false).unwrap();
    let cp1252_parsed = AddonListFile::parse(&cp1252_decoded);
    assert_eq!(
        cp1252_parsed.entries,
        vec![
            ("accenté.vpk".to_string(), false),
            ("unchecked.vpk".to_string(), false),
        ]
    );
    assert_eq!(
        cp1252_parsed.serialize_with_codec(&cp1252_codec),
        cp1252_raw
    );
    assert_eq!(
        decode_addonlist_bytes_with_codec(b"\xff", &cp1252_codec, &|_| false)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );

    let (gbk_on_cp1252, _, _) = encoding_rs::GBK
        .encode("\"AddonList\"\n{\n\t\"求生之路.vpk\"\t\t\"0\"\n\t\"旧模组.vpk\"\t\t\"1\"\n}\n");
    let recovered = decode_addonlist_bytes_with_codec(&gbk_on_cp1252, &cp1252_codec, &|key| {
        key == "求生之路.vpk"
    })
    .unwrap();
    assert_eq!(
        AddonListFile::parse(&recovered).entries,
        vec![
            ("求生之路.vpk".to_string(), false),
            ("旧模组.vpk".to_string(), true),
        ]
    );

    // UTF-16LE with BOM decodes cleanly when well-formed.
    let utf16_text = "\"AddonList\"\n{\n\t\"求生之路.vpk\"\t\t\"0\"\n}\n";
    let mut utf16le = vec![0xFF, 0xFE];
    for unit in utf16_text.encode_utf16() {
        utf16le.extend_from_slice(&unit.to_le_bytes());
    }
    let utf8_codec = TestAnsiCodec {
        encoding: encoding_rs::UTF_8,
        non_utf8: false,
        single_byte: false,
    };
    let utf16_decoded =
        decode_addonlist_bytes_with_codec(&utf16le, &utf8_codec, &|_| false).unwrap();
    assert_eq!(
        AddonListFile::parse(&utf16_decoded).entries,
        vec![("求生之路.vpk".to_string(), false)]
    );
}

#[test]
fn addonlist_preserves_order_casing_and_unpacked_state_with_single_backslash_format() {
    // Mix real L4D2 single-backslash (`workshop\999.vpk`, disabled in-game as `"0"` and untouched),
    // legacy escaped (`workshop\\123456.vpk`, explicitly re-activated), trailing-backslash unpacked dir,
    // and both enabled + disabled unpacked addon folders.
    let raw = "\"AddonList\"\n{\n\t\"MyCustomSkin.vpk\"\t\t\"1\"\n\t\"OldDisabled.vpk\"\t\t\"1\"\n\t\"workshop\\\\123456.vpk\"\t\t\"0\"\n\t\"workshop\\999.vpk\"\t\t\"0\"\n\t\"unpacked_enabled\"\t\t\"1\"\n\t\"unpacked_disabled\"\t\t\"0\"\n\t\"trailing_slash_dir\\\"\t\t\"1\"\n}\n";
    let mut parsed = AddonListFile::parse(raw);
    parsed.reconcile_vpks(
        &[
            "mycustomskin.vpk".to_string(),
            "workshop/123456.vpk".to_string(),
            r"workshop\999.vpk".to_string(),
            "NewlyAdded.vpk".to_string(),
        ],
        &["workshop/123456.vpk".to_string()],
    );

    assert_eq!(
        parsed.entries,
        vec![
            ("MyCustomSkin.vpk".to_string(), true),
            (r"workshop\123456.vpk".to_string(), true),
            (r"workshop\999.vpk".to_string(), false),
            ("unpacked_enabled".to_string(), true),
            ("unpacked_disabled".to_string(), false),
            ("trailing_slash_dir\\".to_string(), true),
            ("NewlyAdded.vpk".to_string(), true),
        ]
    );

    let serialized = parsed.serialize();
    assert!(
        serialized.contains("\t\"workshop\\123456.vpk\"\t\t\"1\"\n"),
        "must write single raw backslash matching engine.dll KeyValues (m_bHasEscapeSequences = 0): {serialized}"
    );
    assert!(
        !serialized.contains(r"workshop\\"),
        "must never write double backslashes to addonlist.txt: {serialized}"
    );
    assert!(
        serialized.contains("\t\"unpacked_disabled\"\t\t\"0\"\n"),
        "must preserve disabled state of non-.vpk unpacked folders: {serialized}"
    );

    let round_trip = AddonListFile::parse(&serialized);
    assert_eq!(round_trip, parsed);

    let inline = AddonListFile::parse(
        "\"AddonList\" { \"a.vpk\" \"1\" \"nested\" { \"sub\" \"0\" } \"b.vpk\" \"0\" }",
    );
    assert_eq!(
        inline.entries,
        vec![("a.vpk".to_string(), true), ("b.vpk".to_string(), false)]
    );
}

#[test]
fn reorder_by_priority_preserves_flags_casing_unpacked_dirs_and_sinks_dummies() {
    let mut list = AddonListFile {
        entries: vec![
            ("workshop\\111.vpk".into(), true), // dummy
            ("LowSkin.vpk".into(), true),
            ("unpacked_dev_mod".into(), true),
            ("workshop\\999.vpk".into(), false), // unchecked in-game
            ("extra_unmanaged.vpk".into(), true),
            ("HighSkin.vpk".into(), true),
        ],
    };

    list.reorder_by_priority(
        &[
            "highskin.vpk".into(),
            "workshop/999.vpk".into(),
            "lowskin.vpk".into(),
        ],
        &["workshop\\111.vpk".into()],
    );

    assert_eq!(
        list.entries,
        vec![
            ("HighSkin.vpk".into(), true),
            ("workshop\\999.vpk".into(), false),
            ("LowSkin.vpk".into(), true),
            ("extra_unmanaged.vpk".into(), true),
            ("unpacked_dev_mod".into(), true),
            ("workshop\\111.vpk".into(), true),
        ]
    );
}

#[test]
fn reorder_by_priority_noop_when_empty() {
    let orig = vec![
        ("b.vpk".into(), true),
        ("a.vpk".into(), false),
        ("dir_mod".into(), true),
    ];
    let mut list = AddonListFile {
        entries: orig.clone(),
    };
    list.reorder_by_priority(&[], &[]);
    assert_eq!(list.entries, orig);
}
