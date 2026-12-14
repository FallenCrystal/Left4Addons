use super::{tokenize_addonlist_kv, AddonListFile, KvListToken};
use std::io;

const LEGACY_FALLBACK_ENCODINGS: &[&encoding_rs::Encoding] = &[
    encoding_rs::GB18030,
    encoding_rs::BIG5,
    encoding_rs::SHIFT_JIS,
    encoding_rs::EUC_KR,
    encoding_rs::WINDOWS_1252,
    encoding_rs::WINDOWS_1251,
    encoding_rs::WINDOWS_1250,
    encoding_rs::WINDOWS_1254,
    encoding_rs::WINDOWS_1253,
    encoding_rs::WINDOWS_1255,
    encoding_rs::WINDOWS_1256,
    encoding_rs::WINDOWS_1257,
    encoding_rs::WINDOWS_1258,
    encoding_rs::WINDOWS_874,
];

pub(super) trait AnsiCodec {
    fn is_non_utf8(&self) -> bool;
    fn is_single_byte(&self) -> bool;
    fn decode_strict(&self, bytes: &[u8]) -> Option<String>;
    fn encode_strict(&self, text: &str) -> Option<Vec<u8>>;
}

#[cfg(not(windows))]
pub(super) struct Utf8OnlyCodec;

#[cfg(not(windows))]
impl AnsiCodec for Utf8OnlyCodec {
    fn is_non_utf8(&self) -> bool {
        false
    }

    fn is_single_byte(&self) -> bool {
        false
    }

    fn decode_strict(&self, bytes: &[u8]) -> Option<String> {
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    }

    fn encode_strict(&self, text: &str) -> Option<Vec<u8>> {
        Some(text.as_bytes().to_vec())
    }
}

#[cfg(windows)]
pub(super) struct Win32AcpCodec;

#[cfg(windows)]
impl Win32AcpCodec {
    fn acp() -> u32 {
        unsafe { windows_sys::Win32::Globalization::GetACP() }
    }
}

#[cfg(windows)]
impl AnsiCodec for Win32AcpCodec {
    fn is_non_utf8(&self) -> bool {
        Self::acp() != windows_sys::Win32::Globalization::CP_UTF8
    }

    fn is_single_byte(&self) -> bool {
        !matches!(Self::acp(), 932 | 936 | 949 | 950 | 54936 | 65001)
    }

    fn decode_strict(&self, bytes: &[u8]) -> Option<String> {
        use windows_sys::Win32::Globalization::{
            MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS,
        };

        if bytes.is_empty() {
            return Some(String::new());
        }
        let byte_len = i32::try_from(bytes.len()).ok()?;
        let wide_len = unsafe {
            MultiByteToWideChar(
                CP_ACP,
                MB_ERR_INVALID_CHARS,
                bytes.as_ptr(),
                byte_len,
                std::ptr::null_mut(),
                0,
            )
        };
        if wide_len <= 0 {
            return None;
        }
        let mut wide = vec![0u16; wide_len as usize];
        let written = unsafe {
            MultiByteToWideChar(
                CP_ACP,
                MB_ERR_INVALID_CHARS,
                bytes.as_ptr(),
                byte_len,
                wide.as_mut_ptr(),
                wide_len,
            )
        };
        if written <= 0 {
            return None;
        }
        wide.truncate(written as usize);
        let decoded = String::from_utf16(&wide).ok()?;
        if contains_disallowed_control(&decoded) {
            return None;
        }
        Some(decoded)
    }

    fn encode_strict(&self, text: &str) -> Option<Vec<u8>> {
        use windows_sys::core::BOOL;
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_INVALID_FLAGS, FALSE};
        use windows_sys::Win32::Globalization::{
            WideCharToMultiByte, CP_ACP, CP_UTF8, WC_NO_BEST_FIT_CHARS,
        };

        if text.is_empty() {
            return Some(Vec::new());
        }
        let acp = Self::acp();
        if acp == CP_UTF8 {
            return Some(text.as_bytes().to_vec());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let wide_len = i32::try_from(wide.len()).ok()?;
        // GB18030 (CP 54936) encodes all Unicode scalar values losslessly and rejects
        // both `WC_NO_BEST_FIT_CHARS` and non-NULL `lpUsedDefaultChar`.
        let is_gb18030 = acp == 54936;
        let try_encode = |flags: u32, check_default: bool| -> Result<Option<Vec<u8>>, u32> {
            let mut used_default: BOOL = FALSE;
            let used_default_ptr: *mut BOOL = if check_default {
                &mut used_default
            } else {
                std::ptr::null_mut()
            };
            let needed = unsafe {
                WideCharToMultiByte(
                    CP_ACP,
                    flags,
                    wide.as_ptr(),
                    wide_len,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null(),
                    used_default_ptr,
                )
            };
            if needed <= 0 {
                return Err(unsafe { GetLastError() });
            }
            if check_default && used_default != FALSE {
                return Ok(None);
            }
            let mut out = vec![0u8; needed as usize];
            used_default = FALSE;
            let used_default_ptr: *mut BOOL = if check_default {
                &mut used_default
            } else {
                std::ptr::null_mut()
            };
            let written = unsafe {
                WideCharToMultiByte(
                    CP_ACP,
                    flags,
                    wide.as_ptr(),
                    wide_len,
                    out.as_mut_ptr(),
                    needed,
                    std::ptr::null(),
                    used_default_ptr,
                )
            };
            if written <= 0 {
                return Err(unsafe { GetLastError() });
            }
            if check_default && used_default != FALSE {
                return Ok(None);
            }
            out.truncate(written as usize);
            Ok(Some(out))
        };

        if is_gb18030 {
            return try_encode(0, false).ok().flatten();
        }
        match try_encode(WC_NO_BEST_FIT_CHARS, true) {
            Ok(encoded) => encoded,
            Err(ERROR_INVALID_FLAGS) => try_encode(0, true)
                .ok()
                .flatten()
                .filter(|encoded| self.decode_strict(encoded).as_deref() == Some(text)),
            Err(_) => None,
        }
    }
}

#[cfg(windows)]
pub(super) fn system_ansi_codec() -> Win32AcpCodec {
    Win32AcpCodec
}

#[cfg(not(windows))]
pub(super) fn system_ansi_codec() -> Utf8OnlyCodec {
    Utf8OnlyCodec
}

fn contains_disallowed_control(text: &str) -> bool {
    text.chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))
}

fn has_valid_addonlist_structure(text: &str) -> bool {
    let content = text.strip_prefix('\u{feff}').unwrap_or(text);
    let tokens = tokenize_addonlist_kv(content);
    if tokens.is_empty() {
        return true;
    }
    let mut saw_open = false;
    let mut depth = 0usize;
    for tok in &tokens {
        match tok {
            KvListToken::OpenBrace => {
                saw_open = true;
                depth += 1;
            }
            KvListToken::CloseBrace => {
                depth = depth.saturating_sub(1);
            }
            KvListToken::Atom(_) => {}
        }
    }
    saw_open && depth == 0
}

fn extract_line_non_ascii_keys(line: &str) -> Vec<String> {
    let parsed = if line.contains('{') {
        AddonListFile::parse(line).entries
    } else {
        AddonListFile::parse(&format!("\"AddonList\" {{\n{line}\n}}")).entries
    };
    parsed
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| !key.is_ascii())
        .collect()
}

fn count_disk_hits<F: Fn(&str) -> bool>(line: &str, key_exists: &F) -> usize {
    extract_line_non_ascii_keys(line)
        .iter()
        .filter(|key| key_exists(key))
        .count()
}

pub(super) fn decode_with_encoding_rs_strict(
    enc: &'static encoding_rs::Encoding,
    bytes: &[u8],
) -> Option<String> {
    let decoded = enc.decode_without_bom_handling_and_without_replacement(bytes)?;
    if contains_disallowed_control(&decoded) {
        return None;
    }
    Some(decoded.into_owned())
}

fn decode_utf16_addonlist(rest: &[u8], read_unit: fn([u8; 2]) -> u16) -> io::Result<String> {
    if rest.is_empty() || !rest.len().is_multiple_of(2) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "addonlist.txt contains truncated UTF-16 data",
        ));
    }
    let (pairs, _) = rest.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().copied().map(read_unit).collect();
    let decoded = String::from_utf16(&units).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "addonlist.txt contains invalid UTF-16 data",
        )
    })?;
    if contains_disallowed_control(&decoded) || !has_valid_addonlist_structure(&decoded) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "addonlist.txt does not contain a valid AddonList block",
        ));
    }
    Ok(decoded)
}

enum DecodedLine<'a> {
    Resolved {
        text: String,
        non_utf8: bool,
    },
    AcpOnly {
        raw: &'a [u8],
        acp: String,
        acp_hits: usize,
    },
    Ambiguous {
        utf8: String,
        acp: String,
    },
    Unresolved {
        raw: &'a [u8],
    },
}

fn best_group_legacy_decode<F: Fn(&str) -> bool>(
    raw_lines: &[&[u8]],
    key_exists: &F,
) -> Option<Vec<String>> {
    let mut best: Option<(usize, Vec<String>)> = None;
    for &enc in LEGACY_FALLBACK_ENCODINGS {
        let mut decoded_group = Vec::with_capacity(raw_lines.len());
        let mut total_hits = 0usize;
        let mut all_ok = true;
        for &raw_line in raw_lines {
            let Some(decoded) = decode_with_encoding_rs_strict(enc, raw_line) else {
                all_ok = false;
                break;
            };
            total_hits += count_disk_hits(&decoded, key_exists);
            decoded_group.push(decoded);
        }
        if all_ok && total_hits > 0 && best.as_ref().is_none_or(|(hits, _)| total_hits > *hits) {
            best = Some((total_hits, decoded_group));
        }
    }
    best.map(|(_, decoded)| decoded)
}

fn best_single_line_legacy_decode<F: Fn(&str) -> bool>(
    raw_line: &[u8],
    key_exists: &F,
) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for &enc in LEGACY_FALLBACK_ENCODINGS {
        let Some(decoded) = decode_with_encoding_rs_strict(enc, raw_line) else {
            continue;
        };
        let hits = count_disk_hits(&decoded, key_exists);
        if hits > 0 && best.as_ref().is_none_or(|(best_hits, _)| hits > *best_hits) {
            best = Some((hits, decoded));
        }
    }
    best.map(|(_, decoded)| decoded)
}

pub(super) fn decode_addonlist_bytes_with_codec<C, F>(
    raw: &[u8],
    codec: &C,
    key_exists: &F,
) -> io::Result<String>
where
    C: AnsiCodec,
    F: Fn(&str) -> bool,
{
    if raw.is_empty() || raw.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(String::from_utf8(raw.to_vec()).expect("ASCII is valid UTF-8"));
    }

    let body = if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        if rest.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "addonlist.txt contains NUL bytes",
            ));
        }
        if let Ok(text) = std::str::from_utf8(rest) {
            return Ok(text.to_owned());
        }
        rest
    } else if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16_addonlist(rest, u16::from_le_bytes);
    } else if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16_addonlist(rest, u16::from_be_bytes);
    } else {
        raw
    };

    if body.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "addonlist.txt contains NUL bytes",
        ));
    }

    if body.is_ascii() {
        return Ok(String::from_utf8(body.to_vec()).expect("ASCII is valid UTF-8"));
    }

    let mut lines: Vec<DecodedLine<'_>> = body
        .split_inclusive(|&b| b == b'\n')
        .map(|line| {
            if line.is_ascii() {
                return DecodedLine::Resolved {
                    text: std::str::from_utf8(line)
                        .expect("ASCII is valid UTF-8")
                        .to_owned(),
                    non_utf8: false,
                };
            }
            let utf8 = std::str::from_utf8(line).ok().map(str::to_owned);
            let acp = if codec.is_non_utf8() {
                codec.decode_strict(line)
            } else {
                None
            };
            match (utf8, acp) {
                (Some(text), None) => DecodedLine::Resolved {
                    text,
                    non_utf8: false,
                },
                (None, Some(acp)) => {
                    let acp_hits = count_disk_hits(&acp, key_exists);
                    DecodedLine::AcpOnly {
                        raw: line,
                        acp,
                        acp_hits,
                    }
                }
                (Some(utf8), Some(acp)) => DecodedLine::Ambiguous { utf8, acp },
                (None, None) => DecodedLine::Unresolved { raw: line },
            }
        })
        .collect();

    // First try a single disk-verified legacy encoding across all unresolved and zero-hit ACP
    // lines (covers legacy GBK/Shift_JIS/Big5/etc. files on Windows UTF-8 Beta, Linux/Proton,
    // or a different system locale such as CP1252).
    let unresolved_and_zero_hit_indices: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| match line {
            DecodedLine::Unresolved { .. } | DecodedLine::AcpOnly { acp_hits: 0, .. } => Some(idx),
            _ => None,
        })
        .collect();
    if !unresolved_and_zero_hit_indices.is_empty() {
        let group_raw: Vec<&[u8]> = unresolved_and_zero_hit_indices
            .iter()
            .map(|&idx| match &lines[idx] {
                DecodedLine::Unresolved { raw } | DecodedLine::AcpOnly { raw, .. } => *raw,
                _ => unreachable!(),
            })
            .collect();
        if let Some(decoded_group) = best_group_legacy_decode(&group_raw, key_exists) {
            for (idx, text) in unresolved_and_zero_hit_indices
                .into_iter()
                .zip(decoded_group)
            {
                lines[idx] = DecodedLine::Resolved {
                    text,
                    non_utf8: true,
                };
            }
        }
    }

    // If any unresolved lines remain, try a single legacy encoding across just those lines,
    // then per-line disk-verified legacy decoding. Fail closed if any line remains unresolved.
    let unresolved_indices: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| matches!(line, DecodedLine::Unresolved { .. }).then_some(idx))
        .collect();
    if !unresolved_indices.is_empty() {
        let group_raw: Vec<&[u8]> = unresolved_indices
            .iter()
            .map(|&idx| match &lines[idx] {
                DecodedLine::Unresolved { raw } => *raw,
                _ => unreachable!(),
            })
            .collect();
        if let Some(decoded_group) = best_group_legacy_decode(&group_raw, key_exists) {
            for (idx, text) in unresolved_indices.into_iter().zip(decoded_group) {
                lines[idx] = DecodedLine::Resolved {
                    text,
                    non_utf8: true,
                };
            }
        } else {
            for idx in unresolved_indices {
                let raw_line = match &lines[idx] {
                    DecodedLine::Unresolved { raw } => *raw,
                    _ => unreachable!(),
                };
                let Some(text) = best_single_line_legacy_decode(raw_line, key_exists) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "stream did not contain valid UTF-8 or system ANSI text",
                    ));
                };
                lines[idx] = DecodedLine::Resolved {
                    text,
                    non_utf8: true,
                };
            }
        }
    }

    // Per-line legacy check for any remaining zero-hit ACP lines (e.g. a mixed CP1252 + GBK
    // file where one line matched CP1252 on disk and another line matches GBK on disk).
    for line in &mut lines {
        if let DecodedLine::AcpOnly {
            raw, acp_hits: 0, ..
        } = line
        {
            if let Some(text) = best_single_line_legacy_decode(raw, key_exists) {
                *line = DecodedLine::Resolved {
                    text,
                    non_utf8: true,
                };
            }
        }
    }

    let file_has_acp_only = lines
        .iter()
        .any(|line| matches!(line, DecodedLine::AcpOnly { .. }));

    let mut used_non_utf8 = false;
    let mut decoded = String::with_capacity(body.len());
    for line in lines {
        match line {
            DecodedLine::Resolved { text, non_utf8 } => {
                used_non_utf8 |= non_utf8;
                decoded.push_str(&text);
            }
            DecodedLine::AcpOnly { acp, .. } => {
                used_non_utf8 = true;
                decoded.push_str(&acp);
            }
            DecodedLine::Ambiguous { utf8, acp } => {
                let utf8_hits = count_disk_hits(&utf8, key_exists);
                let acp_hits = count_disk_hits(&acp, key_exists);
                let choose_acp = if acp_hits != utf8_hits {
                    acp_hits > utf8_hits
                } else if file_has_acp_only {
                    !(codec.is_single_byte() && codec.encode_strict(&utf8).is_none())
                } else {
                    false
                };
                if choose_acp {
                    used_non_utf8 = true;
                    decoded.push_str(&acp);
                } else {
                    decoded.push_str(&utf8);
                }
            }
            DecodedLine::Unresolved { .. } => unreachable!("unresolved lines returned above"),
        }
    }

    if used_non_utf8 && !has_valid_addonlist_structure(&decoded) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "addonlist.txt does not contain a valid AddonList block",
        ));
    }

    Ok(decoded)
}
