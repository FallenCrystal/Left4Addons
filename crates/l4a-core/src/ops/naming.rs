use super::{strip_suffix_ascii_case, L4D2_MAX_ADDON_PATH_BYTES};
use crate::error::CoreError;
use l4a_protocol::{InvalidCharReplace, RenameRuleConfig, WorkshopId};
use std::path::Path;

fn is_win_invalid_char(c: char) -> bool {
    matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
}

fn is_windows_reserved_name(stem: &str) -> bool {
    let head = stem.split('.').next().unwrap_or(stem);
    let upper = head.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// 非 Windows 平台始终按 UTF-8 测量路径长度，不允许关闭该开关。
pub fn normalize_rename_rules(rules: &mut RenameRuleConfig) {
    if !cfg!(target_os = "windows") {
        rules.measure_utf8_path_limit = true;
    }
}

fn effective_measure_utf8(rules: &RenameRuleConfig) -> bool {
    cfg!(not(target_os = "windows")) || rules.measure_utf8_path_limit
}

#[cfg(target_os = "windows")]
fn win32_acp_byte_len(text: &str) -> usize {
    use windows_sys::Win32::Globalization::{GetACP, WideCharToMultiByte, CP_ACP, CP_UTF8};

    if text.is_empty() {
        return 0;
    }
    if unsafe { GetACP() } == CP_UTF8 {
        return text.len();
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let Ok(wide_len) = i32::try_from(wide.len()) else {
        return text.len();
    };
    let needed = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            wide.as_ptr(),
            wide_len,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if needed <= 0 {
        text.len()
    } else {
        needed as usize
    }
}

/// 测量路径在目标编码下的字节长度（不包含结尾 NUL）。
pub fn measure_path_bytes(path: &Path, measure_utf8: bool) -> usize {
    let text = path.to_string_lossy();
    if measure_utf8 {
        return text.len();
    }
    #[cfg(target_os = "windows")]
    {
        win32_acp_byte_len(&text)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = text;
        unreachable!("non-Windows always measures UTF-8 path bytes")
    }
}

fn split_dir_suffix(stem: &str, preserve_dir_suffix: bool) -> (&str, &str) {
    if preserve_dir_suffix {
        if let Some(head) = strip_suffix_ascii_case(stem, "_dir").filter(|head| {
            !head
                .trim_matches(|c: char| c == '.' || c.is_whitespace())
                .is_empty()
        }) {
            return (head, &stem[head.len()..]);
        }
    }
    (stem, "")
}

fn trim_truncated_head(truncated: &str) -> String {
    let cleaned = truncated.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if cleaned.is_empty() {
        truncated.chars().take(1).collect()
    } else {
        cleaned.to_string()
    }
}

fn truncate_stem_to_max_chars(stem: &str, max_base: usize, preserve_dir_suffix: bool) -> String {
    let (head, dir_suffix) = split_dir_suffix(stem, preserve_dir_suffix);
    let max_head = max_base.saturating_sub(dir_suffix.chars().count()).max(1);
    let bounded_head = if head.chars().count() > max_head {
        let truncated: String = head.chars().take(max_head).collect();
        trim_truncated_head(&truncated)
    } else {
        head.to_string()
    };
    format!("{bounded_head}{dir_suffix}")
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

fn clamp_stem_to_path_limit(
    stem: &str,
    base_dir: &Path,
    measure_utf8: bool,
    preserve_dir_suffix: bool,
) -> String {
    let (head, dir_suffix) = split_dir_suffix(stem, preserve_dir_suffix);
    let ext = format!("{dir_suffix}.vpk");

    let fits = |candidate_head: &str| {
        let full = base_dir.join(format!("{candidate_head}{ext}"));
        measure_path_bytes(&full, measure_utf8) <= L4D2_MAX_ADDON_PATH_BYTES
    };

    if fits(head) {
        return format!("{head}{ext}");
    }

    let chars: Vec<char> = head.chars().collect();
    if chars.is_empty() {
        return format!("{head}{ext}");
    }

    let mut lo = 1usize;
    let mut hi = chars.len();
    let mut best = 1usize;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let candidate: String = chars[..mid].iter().collect();
        if fits(&candidate) {
            best = mid;
            lo = mid + 1;
        } else {
            if mid == 1 {
                break;
            }
            hi = mid - 1;
        }
    }

    let mut truncated = trim_truncated_head(&chars[..best].iter().collect::<String>());
    if is_windows_reserved_name(&format!("{truncated}{dir_suffix}")) {
        let mut with_prefix = format!("_{truncated}");
        while with_prefix.chars().count() > 1 && !fits(&with_prefix) {
            with_prefix.pop();
            while with_prefix.ends_with(['.', ' ']) {
                with_prefix.pop();
            }
        }
        truncated = with_prefix;
    }

    format!("{truncated}{ext}")
}

/// 按规则清洗文件名并保证输出以 `.vpk` 结尾。
pub fn sanitize_vpk_filename(raw_name: &str, rules: &RenameRuleConfig) -> String {
    sanitize_vpk_filename_with_options(raw_name, rules, None, false)
}

/// 按规则清洗文件名，并在指定目录内受 L4D2 `char _[128]` 绝对路径上限约束。
pub fn sanitize_vpk_filename_in_dir(
    raw_name: &str,
    rules: &RenameRuleConfig,
    base_dir: Option<&Path>,
) -> String {
    sanitize_vpk_filename_with_options(raw_name, rules, base_dir, false)
}

/// 校验重命名规则合法性（禁止将正数最大文件名长度设为过小值）。
pub fn validate_rename_rules(rules: &RenameRuleConfig) -> Result<(), CoreError> {
    if rules.max_filename_length > 0
        && rules.max_filename_length < l4a_protocol::MIN_MAX_FILENAME_LENGTH
    {
        return Err(CoreError::InvalidInput(format!(
            "最大文件名长度不能小于 {} 个字符（0 表示不限）",
            l4a_protocol::MIN_MAX_FILENAME_LENGTH
        )));
    }
    Ok(())
}

fn convert_fullwidth_char(c: char) -> char {
    match c {
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

fn collapse_double_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if ch == ' ' {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

pub(super) fn sanitize_vpk_filename_with_options(
    raw_name: &str,
    rules: &RenameRuleConfig,
    base_dir: Option<&Path>,
    preserve_dir_suffix: bool,
) -> String {
    let raw_trimmed = raw_name.trim();
    let base = strip_suffix_ascii_case(raw_trimmed, ".vpk.disabled")
        .or_else(|| strip_suffix_ascii_case(raw_trimmed, ".disabled"))
        .or_else(|| strip_suffix_ascii_case(raw_trimmed, ".vpk"))
        .unwrap_or(raw_trimmed);

    let rep = match rules.invalid_char_replace {
        InvalidCharReplace::Space => " ",
        InvalidCharReplace::Empty => "",
        InvalidCharReplace::Underscore => "_",
    };
    let mut cleaned = String::with_capacity(base.len());
    for mut c in base.chars() {
        if c.is_control() {
            continue;
        }
        if rules.convert_fullwidth_to_halfwidth {
            c = convert_fullwidth_char(c);
        }
        if rules.replace_dots && c == '.' {
            c = '_';
        }
        if is_win_invalid_char(c) {
            c = '_';
        }
        if rules.clean_non_ascii && !c.is_ascii() {
            cleaned.push_str(rep);
        } else {
            cleaned.push(c);
        }
    }

    let mut out = cleaned.trim().to_string();
    if rules.enable_remove_double_spaces {
        out = collapse_double_spaces(&out);
    }

    let mut stem = out
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if rules.max_filename_length > 0 && !stem.is_empty() {
        let max_base = rules.max_filename_length.saturating_sub(4).max(1);
        stem = truncate_stem_to_max_chars(&stem, max_base, preserve_dir_suffix);
    }

    let final_base = if stem.is_empty() {
        "addon".to_string()
    } else if is_windows_reserved_name(&stem) {
        let prefixed = format!("_{stem}");
        if rules.max_filename_length > 0 {
            let max_base = rules.max_filename_length.saturating_sub(4).max(1);
            let bounded = truncate_stem_to_max_chars(&prefixed, max_base, preserve_dir_suffix);
            if bounded.is_empty() {
                "addon".to_string()
            } else {
                bounded
            }
        } else {
            prefixed
        }
    } else {
        stem
    };

    if let Some(dir) = base_dir.filter(|d| !d.as_os_str().is_empty()) {
        return clamp_stem_to_path_limit(
            &final_base,
            dir,
            effective_measure_utf8(rules),
            preserve_dir_suffix,
        );
    }

    format!("{final_base}.vpk")
}

/// 按规则组合可读文件名（支持 Workshop ID 前缀与分组前缀）。
pub fn build_target_vpk_name(
    workshop_id: Option<WorkshopId>,
    group_prefix: Option<&str>,
    title: &str,
    rules: &RenameRuleConfig,
) -> String {
    build_target_vpk_name_in_dir(workshop_id, group_prefix, title, rules, None)
}

/// 按规则组合可读文件名，并在指定目录内受 L4D2 `char _[128]` 绝对路径上限约束。
pub fn build_target_vpk_name_in_dir(
    workshop_id: Option<WorkshopId>,
    group_prefix: Option<&str>,
    title: &str,
    rules: &RenameRuleConfig,
    base_dir: Option<&Path>,
) -> String {
    let mut parts = Vec::new();
    if rules.enable_workshop_id_prefix {
        if let Some(wid) = workshop_id {
            parts.push(format!("[{wid}]"));
        }
    }
    if rules.enable_group_prefix {
        if let Some(gp) = group_prefix.filter(|s| !s.trim().is_empty()) {
            parts.push(format!("[{}]", gp.trim()));
        }
    }
    parts.push(title.trim().to_string());
    sanitize_vpk_filename_in_dir(&parts.join(" "), rules, base_dir)
}
