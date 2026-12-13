use crate::db::LocalDb;
use crate::error::CoreError;
use crate::file_changes::{occupied, regular_file, same_file, take_matching_dummy, FileChanges};
use crate::scanner::{scan_and_commit, scan_workspace};
use l4a_protocol::{
    AddonBatchReport, AddonDirType, AddonId, AddonOperationOutcome, AddonOperationResult,
    AddonSummary, AppConfig, InstallState, InvalidCharReplace, IssueId, RenamePreviewItem,
    RenameRuleConfig, WorkshopId,
};
use l4a_vpk::{inspect_dummy_vpk, DummyInspection, DummySpec};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

pub use l4a_protocol::L4D2_MAX_ADDON_PATH_BYTES;

pub(crate) fn append_os_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os: OsString = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

pub(crate) fn strip_suffix_ascii_case<'a>(input: &'a str, suffix: &str) -> Option<&'a str> {
    let start = input.len().checked_sub(suffix.len())?;
    input
        .get(start..)?
        .eq_ignore_ascii_case(suffix)
        .then(|| &input[..start])
}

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

fn sanitize_vpk_filename_with_options(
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

pub fn preview_batch_rename(
    db: &LocalDb,
    config: &AppConfig,
    rules: &RenameRuleConfig,
    addon_ids: &[AddonId],
) -> Result<Vec<RenamePreviewItem>, CoreError> {
    let addons = db.list_addons()?;
    let groups = db.list_user_groups()?;
    let mut first_group_by_addon: HashMap<AddonId, String> = HashMap::new();
    for g in groups {
        for aid in g.addon_ids {
            first_group_by_addon
                .entry(aid)
                .or_insert_with(|| g.name.clone());
        }
    }

    let target_set: HashSet<&AddonId> = addon_ids.iter().collect();
    let mut seen_targets = HashSet::new();
    let mut items = Vec::new();
    let loading_dir =
        (!config.loading_dir.trim().is_empty()).then(|| Path::new(&config.loading_dir));

    for addon in addons {
        if !target_set.is_empty() && !target_set.contains(&addon.id) {
            continue;
        }
        if addon.install_state != InstallState::Installed {
            continue;
        }
        let Some(ref cur_name) = addon.current_file_name else {
            continue;
        };
        let group_prefix = first_group_by_addon.get(&addon.id).map(String::as_str);
        let preferred_meta_title = match config.addon_name_preference {
            l4a_protocol::AddonNamePreference::AddonTitle => addon
                .addon_title
                .as_deref()
                .or(addon.workshop_title.as_deref()),
            l4a_protocol::AddonNamePreference::WorkshopTitle
            | l4a_protocol::AddonNamePreference::FileName => addon
                .workshop_title
                .as_deref()
                .or(addon.addon_title.as_deref()),
        };
        let base_title =
            preferred_meta_title.unwrap_or_else(|| strip_leading_bracket_prefixes(&addon.title));
        let target_vpk = build_target_vpk_name_in_dir(
            addon.workshop_id,
            group_prefix,
            base_title,
            rules,
            loading_dir,
        );
        let conflict = plan_rename(config, &addon, &target_vpk, &mut seen_targets)
            .err()
            .map(|error| error.to_string());

        items.push(RenamePreviewItem {
            addon_id: addon.id,
            current_file_name: cur_name.clone(),
            target_file_name: target_vpk,
            conflict,
        });
    }

    Ok(items)
}

fn strip_leading_bracket_prefixes(raw: &str) -> &str {
    let mut rest = raw.trim();
    while let Some(after_open) = rest.strip_prefix('[') {
        if let Some((_, tail)) = after_open.split_once(']') {
            let trimmed_tail = tail.trim();
            if !trimmed_tail.is_empty() {
                rest = trimmed_tail;
                continue;
            }
        }
        break;
    }
    rest
}

struct RenamePlan<'a> {
    addon: &'a AddonSummary,
    source: &'a Path,
    target: PathBuf,
    sibling: PathBuf,
    vpk_name: String,
}

fn plan_rename<'a>(
    config: &AppConfig,
    addon: &'a AddonSummary,
    vpk_name: &str,
    reserved: &mut HashSet<String>,
) -> Result<Option<RenamePlan<'a>>, CoreError> {
    if addon.primary_dir == Some(AddonDirType::Workshop) {
        return Err(CoreError::Conflict(format!(
            "模组 {} 位于 workshop/ 目录，禁止直接重命名，请先移至 loading/",
            addon.id
        )));
    }
    let source = addon_path(config, addon)?;
    let parent = source
        .parent()
        .ok_or_else(|| CoreError::InvalidInput("无效源目录".into()))?;
    let enabled_path = parent.join(vpk_name);
    let disabled_path = append_os_suffix(&enabled_path, ".disabled");
    let target_key = enabled_path.to_string_lossy().to_ascii_lowercase();
    let (target, sibling) = if addon.enabled {
        (enabled_path, disabled_path)
    } else {
        (disabled_path, enabled_path)
    };
    if source == target {
        return Ok(None);
    }
    let case_only = source
        .to_string_lossy()
        .eq_ignore_ascii_case(&target.to_string_lossy());
    if occupied(&target)?
        && !(case_only && same_file(&regular_file(source)?, &regular_file(&target)?))
    {
        return Err(target_conflict(&target));
    }
    require_free(&sibling)?;
    if !reserved.insert(target_key) {
        return Err(target_conflict(&target));
    }
    Ok(Some(RenamePlan {
        addon,
        source,
        target,
        sibling,
        vpk_name: vpk_name.to_string(),
    }))
}

pub fn apply_renames(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    renames: &[(AddonId, String)],
) -> Result<AddonBatchReport, CoreError> {
    apply_renames_checked(db, config, image_cache_dir, renames, |_| Ok(()))
}

pub(crate) fn apply_renames_checked(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    renames: &[(AddonId, String)],
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    let mut ids = HashSet::new();
    if renames.iter().any(|(id, _)| !ids.insert(id)) {
        return Err(CoreError::InvalidInput("批量重命名包含重复模组 ID".into()));
    }
    let addons = addons_by_id(db)?;
    let mut plans = Vec::with_capacity(renames.len());
    let mut reserved_dests = HashSet::new();
    for (id, raw_name) in renames {
        let plan_result = find_addon(&addons, id).and_then(|addon| {
            let source = addon_path(config, addon)?;
            let companions = companion_dir_chunks(source)?;
            let vpk_name = sanitize_vpk_filename_with_options(
                raw_name,
                &config.rename_rules,
                source.parent(),
                !companions.is_empty(),
            );
            let plan = plan_rename(config, addon, &vpk_name, &mut reserved_dests)?;
            Ok(plan.map(|p| (p, companions)))
        });
        match plan_result {
            Ok(plan) => plans.push((id, plan)),
            Err(error) => {
                let failure = AddonOperationOutcome::Failed {
                    error: error.into(),
                };
                let items = renames
                    .iter()
                    .map(|(addon_id, _)| AddonOperationResult {
                        addon_id: addon_id.clone(),
                        outcome: if addon_id == id {
                            failure.clone()
                        } else {
                            AddonOperationOutcome::NotAttempted
                        },
                    })
                    .collect();
                return Ok(AddonBatchReport {
                    items,
                    refresh_error: None,
                });
            }
        }
    }

    let mut renamed = Vec::new();
    let items = run_batch(plans, |id, entry| {
        let Some((plan, companions)) = entry else {
            return Ok(false);
        };
        check(id)?;
        let companion_pairs = if !companions.is_empty() {
            let target_dir = plan
                .target
                .parent()
                .ok_or_else(|| CoreError::InvalidInput("无效目标目录".into()))?;
            let stem = dir_vpk_chunk_stem(&plan.target).ok_or_else(|| {
                CoreError::InvalidInput("多卷目录包仅支持重命名为 *_dir.vpk".into())
            })?;
            companions
                .into_iter()
                .map(|(idx_suffix, chunk_src)| {
                    let chunk_dst = target_dir.join(format!("{stem}_{idx_suffix}.vpk"));
                    (chunk_src, chunk_dst)
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut updated = plan.addon.clone();
        updated.current_file_name = Some(plan.vpk_name);
        updated.current_path = Some(plan.target.to_string_lossy().into_owned());
        publish_addon_path_with_chunks(
            db,
            &updated,
            plan.source,
            &plan.target,
            Some(&plan.sibling),
            &companion_pairs,
        )?;
        renamed.push(updated);
        Ok(true)
    });
    Ok(refresh_batch(items, || {
        scan_and_commit(db, config, image_cache_dir, renamed, |_, _| Ok(()))
    }))
}

pub fn move_addons(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    target_dir_type: AddonDirType,
) -> Result<AddonBatchReport, CoreError> {
    move_addons_checked(
        db,
        config,
        image_cache_dir,
        addon_ids,
        target_dir_type,
        |_| Ok(()),
    )
}

pub(crate) fn move_addons_checked(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    target_dir_type: AddonDirType,
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    if addon_ids.is_empty() {
        return Ok(AddonBatchReport {
            items: Vec::new(),
            refresh_error: None,
        });
    }
    let target_dir = match target_dir_type {
        AddonDirType::Loading => Path::new(&config.loading_dir),
        AddonDirType::Workshop => Path::new(&config.workshop_dir),
    };
    if target_dir.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput("目标模组目录未配置".into()));
    }
    fs::create_dir_all(target_dir)?;

    let addons = addons_by_id(db)?;
    let mut moved = Vec::new();
    let items = run_batch(addon_ids.iter().map(|id| (id, ())), |id, ()| {
        let addon = find_addon(&addons, id)?;
        let src = addon_path(config, addon)?;
        if addon.primary_dir == Some(target_dir_type) {
            return Ok(false);
        }
        let orig_name = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| CoreError::InvalidInput("无效源文件名".into()))?;

        let (dst, sibling, next_enabled, next_vpk_name) = match target_dir_type {
            AddonDirType::Workshop => {
                let target_vpk = match addon.workshop_id {
                    Some(wid) => format!("{wid}.vpk"),
                    None => strip_suffix_ascii_case(orig_name, ".disabled")
                        .unwrap_or(orig_name)
                        .to_string(),
                };
                let dst = target_dir.join(&target_vpk);
                let disabled_sibling = append_os_suffix(&dst, ".disabled");
                (dst, disabled_sibling, true, target_vpk)
            }
            AddonDirType::Loading => {
                let dst = target_dir.join(orig_name);
                let clean_vpk = strip_suffix_ascii_case(orig_name, ".disabled")
                    .unwrap_or(orig_name)
                    .to_string();
                let sibling = if addon.enabled {
                    append_os_suffix(&dst, ".disabled")
                } else {
                    target_dir.join(&clean_vpk)
                };
                (dst, sibling, addon.enabled, clean_vpk)
            }
        };

        require_free(&sibling)?;
        let source_dir = src
            .parent()
            .ok_or_else(|| CoreError::InvalidInput("无效源目录".into()))?;
        if fs::canonicalize(source_dir)? == fs::canonicalize(target_dir)? {
            return Err(CoreError::Conflict("源目录与目标目录冲突或已变化".into()));
        }

        check(id)?;
        let updated = FileChanges::run(|changes| {
            let chunk_pairs = if target_dir_type == AddonDirType::Loading
                || target_dir_type == AddonDirType::Workshop
            {
                let chunks = companion_dir_chunks(src)?;
                if !chunks.is_empty() {
                    let dst_stem = dir_vpk_chunk_stem(&dst);
                    if let Some(stem) = dst_stem {
                        let mut out = Vec::with_capacity(chunks.len());
                        for (idx_suffix, chunk_src) in chunks {
                            let chunk_dst = target_dir.join(format!("{stem}_{idx_suffix}.vpk"));
                            require_free(&chunk_dst)?;
                            out.push((changes.take(&chunk_src)?, chunk_dst));
                        }
                        out
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if occupied(&dst)? {
                let wid = addon
                    .workshop_id
                    .filter(|_| target_dir_type == AddonDirType::Workshop)
                    .ok_or_else(|| {
                        CoreError::Conflict(format!("目标文件已存在: {}", dst.display()))
                    })?;
                take_matching_dummy(changes, &dst, wid)?;
            }
            let (backup, content_hash) = take_addon_file(changes, addon, src)?;
            changes.publish_copy(&backup, &dst)?;
            for (chunk_backup, chunk_dst) in chunk_pairs {
                changes.publish_copy(&chunk_backup, &chunk_dst)?;
            }

            let mut has_dummy = false;
            if let Some(wid) = addon
                .workshop_id
                .filter(|_| target_dir_type == AddonDirType::Loading && config.enable_dummy_bypass)
            {
                if config.workshop_dir.trim().is_empty() {
                    return Err(CoreError::InvalidInput(
                        "已启用 Dummy Bypass，但未配置 workshop_dir".into(),
                    ));
                }
                let dummy_path = Path::new(&config.workshop_dir).join(format!("{wid}.vpk"));
                take_matching_dummy(changes, &dummy_path, wid)?;
                changes.publish_dummy(
                    &dst,
                    &dummy_path,
                    &DummySpec {
                        workshop_id: wid,
                        original_hash: content_hash,
                        original_size: addon.file_size,
                        original_time_updated: addon.remote_time_updated,
                    },
                )?;
                has_dummy = true;
            }

            let mut updated = addon.clone();
            updated.primary_dir = Some(target_dir_type);
            updated.enabled = next_enabled;
            updated.current_file_name = Some(next_vpk_name);
            updated.current_path = Some(dst.to_string_lossy().into_owned());
            updated.has_dummy_bypass = has_dummy;
            changes.verify()?;
            require_free(&sibling)?;
            db.update_addon_file_state(&updated)?;
            Ok(updated)
        })?;
        moved.push(updated);
        Ok(true)
    });

    let moved_to_workshop: Vec<_> = moved
        .iter()
        .filter(|addon| addon.primary_dir == Some(AddonDirType::Workshop))
        .filter_map(|addon| addon.workshop_id)
        .collect();
    Ok(refresh_batch(items, || {
        scan_and_commit(db, config, image_cache_dir, moved, |tx, _| {
            for wid in moved_to_workshop {
                LocalDb::mark_issue_resolved_tx(tx, &IssueId(format!("new_ws_{wid}")))?;
            }
            Ok(())
        })
    }))
}

pub fn toggle_addons<'a>(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    toggles: impl IntoIterator<Item = (&'a AddonId, bool)>,
    allow_workshop_dir: bool,
) -> Result<AddonBatchReport, CoreError> {
    toggle_addons_checked(
        db,
        config,
        image_cache_dir,
        toggles,
        allow_workshop_dir,
        |_| Ok(()),
    )
}

pub(crate) fn toggle_addons_checked<'a>(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    toggles: impl IntoIterator<Item = (&'a AddonId, bool)>,
    allow_workshop_dir: bool,
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    let addons = addons_by_id(db)?;
    let mut changed = Vec::new();
    let items = run_batch(toggles, |id, enabled| {
        let addon = find_addon(&addons, id)?;
        if addon.enabled == enabled {
            return Ok(false);
        }
        if addon.primary_dir == Some(AddonDirType::Workshop) && !allow_workshop_dir {
            return Err(CoreError::Conflict(format!(
                "模组 {id} 位于 workshop/ 目录，禁止直接切换启用状态，请先移至 loading/"
            )));
        }
        let src = addon_path(config, addon)?;
        let name = src
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| CoreError::InvalidInput("无效源文件名".into()))?;
        let dst = if enabled {
            let enabled_name = strip_suffix_ascii_case(name, ".disabled")
                .ok_or_else(|| CoreError::Conflict("文件启用状态已变化，请重新扫描".into()))?;
            src.with_file_name(enabled_name)
        } else {
            append_os_suffix(src, ".disabled")
        };
        require_free(&dst)?;
        check(id)?;
        let mut updated = addon.clone();
        updated.enabled = enabled;
        updated.current_path = Some(dst.to_string_lossy().into_owned());
        publish_addon_path(db, &updated, src, &dst, None)?;
        changed.push(updated);
        Ok(true)
    });

    Ok(refresh_batch(items, || {
        scan_and_commit(db, config, image_cache_dir, changed, |_, _| Ok(()))
    }))
}

pub fn delete_addons(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    delete_disk_file: bool,
    purge_known_record: bool,
) -> Result<AddonBatchReport, CoreError> {
    delete_addons_checked(
        db,
        config,
        image_cache_dir,
        addon_ids,
        delete_disk_file,
        purge_known_record,
        |_| Ok(()),
    )
}

pub(crate) fn delete_addons_checked(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    delete_disk_file: bool,
    purge_known_record: bool,
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    let addons = addons_by_id(db)?;
    let items = run_batch(addon_ids.iter().map(|id| (id, ())), |id, ()| {
        let Some(addon) = addons.get(id) else {
            return Ok(false);
        };
        if purge_known_record && !delete_disk_file && addon.install_state == InstallState::Installed
        {
            return Err(CoreError::Conflict(format!("模组 {id} 仍处于安装状态")));
        }
        if delete_disk_file {
            check(id)?;
        }
        FileChanges::run(|changes| {
            let mut removed_file = false;
            if delete_disk_file {
                if addon.current_path.is_some() {
                    let path = addon_path(config, addon)?;
                    if occupied(path)? {
                        take_addon_file(changes, addon, path)?;
                        removed_file = true;
                    }
                    for (_, chunk_path) in companion_dir_chunks(path)? {
                        if occupied(&chunk_path)? {
                            changes.take(&chunk_path)?;
                            removed_file = true;
                        }
                    }
                }
                if let Some(wid) = addon
                    .workshop_id
                    .filter(|_| !config.workshop_dir.is_empty())
                {
                    let dummy_path = Path::new(&config.workshop_dir).join(format!("{wid}.vpk"));
                    if occupied(&dummy_path)?
                        && matches!(inspect_dummy_vpk(&dummy_path), DummyInspection::Dummy(_))
                    {
                        take_matching_dummy(changes, &dummy_path, wid)?;
                        removed_file = true;
                    }
                }
            }
            changes.verify()?;
            if purge_known_record {
                db.delete_addon_record(id)?;
            } else if delete_disk_file && addon.install_state != InstallState::UninstalledKnown {
                db.mark_addon_uninstalled(id)?;
            } else {
                return Ok(removed_file);
            }
            Ok(true)
        })
    });
    Ok(refresh_batch(items, || {
        scan_workspace(db, config, image_cache_dir)
    }))
}

fn addons_by_id(db: &LocalDb) -> Result<HashMap<AddonId, AddonSummary>, CoreError> {
    Ok(db
        .list_addons()?
        .into_iter()
        .map(|addon| (addon.id.clone(), addon))
        .collect())
}

fn find_addon<'a>(
    addons: &'a HashMap<AddonId, AddonSummary>,
    id: &AddonId,
) -> Result<&'a AddonSummary, CoreError> {
    addons
        .get(id)
        .ok_or_else(|| CoreError::NotFound(format!("未找到模组: {id}")))
}

pub(crate) fn addon_path<'a>(
    config: &AppConfig,
    addon: &'a AddonSummary,
) -> Result<&'a Path, CoreError> {
    let path = addon
        .current_path
        .as_deref()
        .map(Path::new)
        .ok_or_else(|| CoreError::InvalidInput(format!("模组未安装: {}", addon.id)))?;
    let directory = match addon.primary_dir {
        Some(AddonDirType::Loading) => &config.loading_dir,
        Some(AddonDirType::Workshop) => &config.workshop_dir,
        None => return Err(CoreError::Conflict("模组目录已变化，请重新扫描".into())),
    };
    if directory.is_empty() || path.parent() != Some(Path::new(directory)) {
        return Err(CoreError::Conflict("模组目录已变化，请重新扫描".into()));
    }
    Ok(path)
}

pub(crate) fn take_addon_file(
    changes: &mut FileChanges,
    addon: &AddonSummary,
    source: &Path,
) -> Result<(PathBuf, String), CoreError> {
    let backup = changes.take(source)?;
    match inspect_dummy_vpk(&backup) {
        DummyInspection::RealVpk {
            content_hash,
            file_size,
            ..
        } if addon.content_hash.as_ref() == Some(&content_hash) && addon.file_size == file_size => {
            Ok((backup, content_hash))
        }
        _ => Err(CoreError::Conflict(format!(
            "源文件已变化，请重新扫描: {}",
            source.display()
        ))),
    }
}

fn publish_addon_path(
    db: &LocalDb,
    addon: &AddonSummary,
    source: &Path,
    target: &Path,
    sibling: Option<&Path>,
) -> Result<(), CoreError> {
    publish_addon_path_with_chunks(db, addon, source, target, sibling, &[])
}

fn publish_addon_path_with_chunks(
    db: &LocalDb,
    addon: &AddonSummary,
    source: &Path,
    target: &Path,
    sibling: Option<&Path>,
    companion_targets: &[(PathBuf, PathBuf)],
) -> Result<(), CoreError> {
    FileChanges::run(|changes| {
        let (backup, _) = take_addon_file(changes, addon, source)?;
        let mut taken_chunks = Vec::with_capacity(companion_targets.len());
        for (chunk_src, chunk_dst) in companion_targets {
            taken_chunks.push((changes.take(chunk_src)?, chunk_dst));
        }
        changes.publish_copy(&backup, target)?;
        for (chunk_backup, chunk_dst) in taken_chunks {
            require_free(chunk_dst)?;
            changes.publish_copy(&chunk_backup, chunk_dst)?;
        }
        changes.verify()?;
        if let Some(sibling) = sibling {
            require_free(sibling)?;
        }
        db.update_addon_file_state(addon)
    })
}

fn dir_vpk_chunk_stem(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let base = strip_suffix_ascii_case(name, ".disabled").unwrap_or(name);
    strip_suffix_ascii_case(base, "_dir.vpk").map(str::to_string)
}

fn companion_dir_chunks(dir_vpk_path: &Path) -> Result<Vec<(String, PathBuf)>, CoreError> {
    let Some(stem) = dir_vpk_chunk_stem(dir_vpk_path) else {
        return Ok(Vec::new());
    };
    let Some(parent) = dir_vpk_path.parent() else {
        return Ok(Vec::new());
    };
    if !parent.is_dir() {
        return Ok(Vec::new());
    }
    let stem_lower = format!("{}_", stem.to_ascii_lowercase());
    let mut chunks = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix(&stem_lower) else {
            continue;
        };
        let Some(digits) = rest.strip_suffix(".vpk") else {
            continue;
        };
        if digits.len() == 3 && digits.bytes().all(|b| b.is_ascii_digit()) {
            chunks.push((digits.to_string(), path));
        }
    }
    chunks.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(chunks)
}

fn require_free(path: &Path) -> Result<(), CoreError> {
    if occupied(path)? {
        return Err(target_conflict(path));
    }
    Ok(())
}

fn target_conflict(path: &Path) -> CoreError {
    CoreError::Conflict(format!("目标文件已存在或重复: {}", path.display()))
}

fn run_batch<'a, T>(
    inputs: impl IntoIterator<Item = (&'a AddonId, T)>,
    mut apply: impl FnMut(&AddonId, T) -> Result<bool, CoreError>,
) -> Vec<AddonOperationResult> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut failed = false;
    for (id, input) in inputs {
        if !seen.insert(id) {
            continue;
        }
        let outcome = if failed {
            AddonOperationOutcome::NotAttempted
        } else {
            match apply(id, input) {
                Ok(true) => AddonOperationOutcome::Applied,
                Ok(false) => AddonOperationOutcome::Unchanged,
                Err(error) => {
                    failed = true;
                    AddonOperationOutcome::Failed {
                        error: error.into(),
                    }
                }
            }
        };
        items.push(AddonOperationResult {
            addon_id: id.clone(),
            outcome,
        });
    }
    items
}

fn refresh_batch<T>(
    items: Vec<AddonOperationResult>,
    refresh: impl FnOnce() -> Result<T, CoreError>,
) -> AddonBatchReport {
    let refresh_error = if items.is_empty() {
        None
    } else {
        refresh().err().map(Into::into)
    };
    AddonBatchReport {
        items,
        refresh_error,
    }
}

pub fn search_by_map_code(db: &LocalDb, query: &str) -> Result<Vec<AddonSummary>, CoreError> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let addons = db.list_addons()?;
    Ok(addons
        .into_iter()
        .filter(|a| {
            a.maps.iter().any(|m| {
                m.code.to_ascii_lowercase().contains(&needle)
                    || m.name.to_ascii_lowercase().contains(&needle)
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_converts_fullwidth_replaces_dots_and_cleans_non_ascii() {
        let mut rules = RenameRuleConfig {
            clean_non_ascii: true,
            ..Default::default()
        };
        for (replacement, expected) in [
            (InvalidCharReplace::Space, "[Pack]_Map (v2_4)_ Part!.vpk"),
            (
                InvalidCharReplace::Underscore,
                "[Pack]_Map (v2_4)___Part!.vpk",
            ),
            (InvalidCharReplace::Empty, "[Pack]_Map (v2_4)_Part!.vpk"),
        ] {
            rules.invalid_char_replace = replacement;
            assert_eq!(
                sanitize_vpk_filename("  [Pack]_Map　（v2.4）：中文Part!.VPK  ", &rules),
                expected
            );
        }

        // Keeping dots and fullwidth disabled
        let raw_rules = RenameRuleConfig {
            convert_fullwidth_to_halfwidth: false,
            replace_dots: false,
            clean_non_ascii: false,
            ..Default::default()
        };
        assert_eq!(
            sanitize_vpk_filename("  Map（v2.4）：Part  One  ", &raw_rules),
            "Map（v2.4）：Part One.vpk"
        );

        // Rejects too-small non-zero max_filename_length, allows 0 and >= MIN_MAX_FILENAME_LENGTH
        assert!(validate_rename_rules(&RenameRuleConfig {
            max_filename_length: 0,
            ..Default::default()
        })
        .is_ok());
        assert!(validate_rename_rules(&RenameRuleConfig {
            max_filename_length: 5,
            ..Default::default()
        })
        .is_err());
        assert!(validate_rename_rules(&RenameRuleConfig {
            max_filename_length: l4a_protocol::MIN_MAX_FILENAME_LENGTH,
            ..Default::default()
        })
        .is_ok());
    }

    #[test]
    fn rename_move_and_delete_preserve_and_cleanup_companion_dir_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let loading = dir.path().join("loading");
        let workshop = dir.path().join("workshop");
        let cache = dir.path().join("cache");
        fs::create_dir_all(&loading).unwrap();
        fs::create_dir_all(&workshop).unwrap();
        fs::create_dir_all(&cache).unwrap();

        let dir_vpk = loading.join("multi_dir.vpk");
        l4a_vpk::write_vpk(
            &dir_vpk,
            &[l4a_vpk::VpkFileToWrite {
                ext: "txt".into(),
                path: "".into(),
                filename: "addoninfo".into(),
                content: br#""AddonInfo" { "addontitle" "Multi Volume" }"#.to_vec(),
            }],
        )
        .unwrap();
        fs::write(loading.join("multi_000.vpk"), b"CHUNK0").unwrap();
        fs::write(loading.join("multi_001.vpk"), b"CHUNK1").unwrap();

        let db = LocalDb::open(&dir.path().join("ops.db")).unwrap();
        let cfg = AppConfig {
            loading_dir: loading.to_string_lossy().into_owned(),
            workshop_dir: workshop.to_string_lossy().into_owned(),
            enable_dummy_bypass: false,
            ..Default::default()
        };

        scan_workspace(&db, &cfg, &cache).unwrap();
        let addon_id = db
            .list_addons()
            .unwrap()
            .into_iter()
            .find(|a| a.title == "Multi Volume")
            .unwrap()
            .id;

        let rename_report = apply_renames(
            &db,
            &cfg,
            &cache,
            &[(addon_id.clone(), "renamed_dir.vpk".into())],
        )
        .unwrap();
        assert_eq!(rename_report.items.len(), 1);
        assert_eq!(
            rename_report.items[0].outcome,
            AddonOperationOutcome::Applied
        );
        assert!(loading.join("renamed_dir.vpk").is_file());
        assert!(loading.join("renamed_000.vpk").is_file());
        assert!(loading.join("renamed_001.vpk").is_file());
        assert!(!loading.join("multi_dir.vpk").exists());
        assert!(!loading.join("multi_000.vpk").exists());
        assert!(!loading.join("multi_001.vpk").exists());

        let move_report = move_addons(
            &db,
            &cfg,
            &cache,
            std::slice::from_ref(&addon_id),
            AddonDirType::Workshop,
        )
        .unwrap();
        assert_eq!(move_report.items[0].outcome, AddonOperationOutcome::Applied);
        assert!(workshop.join("renamed_dir.vpk").is_file());
        assert!(workshop.join("renamed_000.vpk").is_file());
        assert!(workshop.join("renamed_001.vpk").is_file());
        assert!(!loading.join("renamed_dir.vpk").exists());
        assert!(!loading.join("renamed_000.vpk").exists());
        assert!(!loading.join("renamed_001.vpk").exists());

        let del_report = delete_addons(
            &db,
            &cfg,
            &cache,
            std::slice::from_ref(&addon_id),
            true,
            true,
        )
        .unwrap();
        assert_eq!(del_report.items[0].outcome, AddonOperationOutcome::Applied);
        assert!(!workshop.join("renamed_dir.vpk").exists());
        assert!(!workshop.join("renamed_000.vpk").exists());
        assert!(!workshop.join("renamed_001.vpk").exists());
    }

    #[test]
    fn path_limit_clamps_utf8_bytes_without_splitting_chars_or_leaving_reserved_stems() {
        let rules = RenameRuleConfig {
            measure_utf8_path_limit: true,
            ..Default::default()
        };
        let long_dir = Path::new(
            "/home/player/.local/share/Steam/steamapps/common/Left 4 Dead 2/left4dead2/addons",
        );
        // Prefix "/home/.../addons/" is 81 bytes -> 46 bytes left for "<stem>.vpk" -> 42 bytes for stem.
        let name = build_target_vpk_name_in_dir(
            Some(WorkshopId::new(2814104912).unwrap()),
            Some("Campaigns"),
            "中文战役测试标题超级长一二三四五六七八九十",
            &rules,
            Some(long_dir),
        );
        let full = long_dir.join(&name);
        assert!(
            full.to_string_lossy().len() <= L4D2_MAX_ADDON_PATH_BYTES,
            "full path {} exceeded {} bytes",
            full.display(),
            L4D2_MAX_ADDON_PATH_BYTES
        );
        assert!(name.ends_with(".vpk"));

        // Truncating right onto a Windows reserved stem ("CON") must add '_' and still fit.
        let reserved_dir_str = "a".repeat(L4D2_MAX_ADDON_PATH_BYTES - 8); // 119 bytes + '/' = 120, leaving 7 bytes for "<stem>.vpk" -> 3 bytes stem
        let reserved_dir = Path::new(&reserved_dir_str);
        let reserved_name =
            sanitize_vpk_filename_in_dir("CON_long_addon_name.vpk", &rules, Some(reserved_dir));
        assert_eq!(reserved_name, "_CO.vpk");
        assert!(
            reserved_dir.join(&reserved_name).to_string_lossy().len() <= L4D2_MAX_ADDON_PATH_BYTES
        );

        // Trailing dots/spaces exposed after truncation must be stripped.
        let dot_dir_str = "b".repeat(L4D2_MAX_ADDON_PATH_BYTES - 10); // 117 + 1 = 118, leaving 5 bytes for stem
        let dot_dir = Path::new(&dot_dir_str);
        let no_dot_replace_rules = RenameRuleConfig {
            replace_dots: false,
            ..rules.clone()
        };
        let dot_name =
            sanitize_vpk_filename_in_dir("ab.. cdef.vpk", &no_dot_replace_rules, Some(dot_dir));
        assert_eq!(dot_name, "ab.vpk");
        let space_name = sanitize_vpk_filename_in_dir("ab cdef.vpk", &rules, Some(reserved_dir));
        assert_eq!(space_name, "ab.vpk");
    }

    #[test]
    fn normalize_rename_rules_locks_utf8_on_non_windows() {
        let mut rules = RenameRuleConfig {
            measure_utf8_path_limit: false,
            ..Default::default()
        };
        normalize_rename_rules(&mut rules);
        if cfg!(target_os = "windows") {
            assert!(!rules.measure_utf8_path_limit);
        } else {
            assert!(rules.measure_utf8_path_limit);
        }
    }

    #[test]
    fn apply_renames_preserves_dir_suffix_when_clamping_multi_volume_vpk() {
        let dir = tempfile::tempdir().unwrap();
        let base_len = dir.path().to_string_lossy().len();
        // Keep `nested` around ~98 bytes regardless of host temp dir length so `<stem>_dir.vpk`
        // triggers clamping while still leaving room within L4D2_MAX_ADDON_PATH_BYTES (127).
        let pad_len = 90usize.saturating_sub(base_len);
        let nested = if pad_len > 0 {
            dir.path().join("a".repeat(pad_len)).join("addons")
        } else {
            dir.path().join("addons")
        };
        let workshop = dir.path().join("workshop");
        let cache = dir.path().join("cache");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&workshop).unwrap();
        fs::create_dir_all(&cache).unwrap();

        let dir_vpk = nested.join("m_dir.vpk");
        l4a_vpk::write_vpk(
            &dir_vpk,
            &[l4a_vpk::VpkFileToWrite {
                ext: "txt".into(),
                path: "".into(),
                filename: "addoninfo".into(),
                content: br#""AddonInfo" { "addontitle" "Multi" }"#.to_vec(),
            }],
        )
        .unwrap();
        fs::write(nested.join("m_000.vpk"), b"CHUNK0").unwrap();

        let db = LocalDb::open(&dir.path().join("ops.db")).unwrap();
        let cfg = AppConfig {
            loading_dir: nested.to_string_lossy().into_owned(),
            workshop_dir: workshop.to_string_lossy().into_owned(),
            enable_dummy_bypass: false,
            ..Default::default()
        };
        scan_workspace(&db, &cfg, &cache).unwrap();
        let addon_id = db.list_addons().unwrap()[0].id.clone();

        let long_target = format!("{}_dir.vpk", "campaign".repeat(10));
        let report = apply_renames(&db, &cfg, &cache, &[(addon_id.clone(), long_target)]).unwrap();
        assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);

        let updated = &db.list_addons().unwrap()[0];
        let fname = updated.current_file_name.as_deref().unwrap();
        assert!(fname.ends_with("_dir.vpk"));
        let full_path = nested.join(fname);
        assert!(full_path.is_file());
        assert!(
            measure_path_bytes(&full_path, cfg.rename_rules.measure_utf8_path_limit)
                <= L4D2_MAX_ADDON_PATH_BYTES
        );
        assert!(full_path.to_string_lossy().len() <= L4D2_MAX_ADDON_PATH_BYTES);

        // Also ensure max_filename_length preserves _dir when renaming a multi-volume VPK.
        let mut max_len_cfg = cfg.clone();
        max_len_cfg.rename_rules.max_filename_length = 16;
        let clamped_report = apply_renames(
            &db,
            &max_len_cfg,
            &cache,
            &[(addon_id, "very_long_campaign_dir.vpk".into())],
        )
        .unwrap();
        assert_eq!(
            clamped_report.items[0].outcome,
            AddonOperationOutcome::Applied
        );
        let updated2 = &db.list_addons().unwrap()[0];
        let fname2 = updated2.current_file_name.as_deref().unwrap();
        assert!(fname2.ends_with("_dir.vpk"));
        assert!(fname2.chars().count() <= 16);

        // Reserved stem with dots + _dir (when replace_dots = false) must still get '_' prefix.
        let dir_reserved = Path::new("/tmp/addons");
        let no_dots = RenameRuleConfig {
            replace_dots: false,
            ..Default::default()
        };
        assert_eq!(
            sanitize_vpk_filename_with_options("CON.1_dir.vpk", &no_dots, Some(dir_reserved), true),
            "_CON.1_dir.vpk"
        );

        // Leading dots with replace_dots = false + max_filename_length must not collapse _dir stem to "_dir.vpk".
        let no_dots_10 = RenameRuleConfig {
            replace_dots: false,
            max_filename_length: 10,
            ..Default::default()
        };
        assert_eq!(
            sanitize_vpk_filename_with_options("...abcdefgh_dir.vpk", &no_dots_10, None, true),
            "ab_dir.vpk"
        );

        // Reserved stem prefixing stays within max_filename_length and remains idempotent.
        let reserved_clamped = sanitize_vpk_filename("CON.12345.vpk", &no_dots_10);
        assert_eq!(reserved_clamped, "_CON.1.vpk");
        assert!(reserved_clamped.chars().count() <= 10);
        assert_eq!(
            sanitize_vpk_filename(&reserved_clamped, &no_dots_10),
            reserved_clamped
        );

        let no_dots_14 = RenameRuleConfig {
            replace_dots: false,
            max_filename_length: 14,
            ..Default::default()
        };
        let reserved_dir_clamped =
            sanitize_vpk_filename_with_options("CON.12345_dir.vpk", &no_dots_14, None, true);
        assert_eq!(reserved_dir_clamped, "_CON.1_dir.vpk");
        assert!(reserved_dir_clamped.chars().count() <= 14);
        assert_eq!(
            sanitize_vpk_filename_with_options(&reserved_dir_clamped, &no_dots_14, None, true),
            reserved_dir_clamped
        );
    }
}
