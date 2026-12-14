mod encoding;
mod io;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonListSource {
    pub text: String,
    pub raw_bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddonListFile {
    pub entries: Vec<(String, bool)>,
}

impl AddonListFile {
    pub fn parse(content: &str) -> Self {
        let content = content.strip_prefix('\u{feff}').unwrap_or(content);
        let tokens = tokenize_addonlist_kv(content);
        let mut entries: Vec<(String, bool)> = Vec::new();
        let mut depth: usize = 0;
        let mut idx = 0usize;

        while idx < tokens.len() {
            match &tokens[idx] {
                KvListToken::OpenBrace => {
                    depth += 1;
                    idx += 1;
                }
                KvListToken::CloseBrace => {
                    if depth == 0 {
                        idx += 1;
                        continue;
                    }
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    idx += 1;
                }
                KvListToken::Atom(raw_key) => {
                    if depth == 0 {
                        idx += 1;
                        continue;
                    }
                    if depth > 1 {
                        idx += 1;
                        continue;
                    }
                    match tokens.get(idx + 1) {
                        Some(KvListToken::OpenBrace) => {
                            // Skip unexpected nested block under AddonList instead of flattening child pairs.
                            depth += 1;
                            idx += 2;
                        }
                        Some(KvListToken::Atom(raw_val)) => {
                            let key = normalize_addonlist_key(raw_key);
                            let enabled = raw_val.trim() != "0";
                            if !key.is_empty() {
                                if let Some(existing) = entries
                                    .iter_mut()
                                    .find(|(k, _)| k.eq_ignore_ascii_case(&key))
                                {
                                    existing.1 = enabled;
                                } else {
                                    entries.push((key, enabled));
                                }
                            }
                            idx += 2;
                        }
                        _ => {
                            idx += 1;
                        }
                    }
                }
            }
        }

        Self { entries }
    }

    pub fn serialize(&self) -> String {
        let mut out = String::from("\"AddonList\"\n{\n");
        for (key, enabled) in &self.entries {
            // `engine.dll!LoadAddonListFile` (+0x17E2E0) constructs `KeyValues("", 0, 0)` with
            // `m_bHasEscapeSequences = 0`, so L4D2 reads and writes single raw backslashes
            // (e.g. `"workshop\12345.vpk"`). Double-escaping `\` to `\\` breaks L4D2 key lookup.
            let sanitized = key.replace('"', "");
            let flag = if *enabled { "1" } else { "0" };
            out.push_str(&format!("\t\"{sanitized}\"\t\t\"{flag}\"\n"));
        }
        out.push_str("}\n");
        out
    }

    /// 按当前磁盘上实际存在的 `.vpk` 相对路径列表对账更新 `AddonList`（与 `engine.dll!UpdateAddonListFile` 一致）：
    /// - 保留既有顺序、原始大小写、非 `.vpk` 解包目录型模组状态，以及**既有未操作 `.vpk` 条目原有的 `"0"` / `"1"` 状态**
    ///   （绝不把玩家在游戏内手动禁用的 `"0"` 模组擅自改回 `"1"`）；
    /// - 仅对本次显式激活的 `activated_relative_vpks` 将既有 `"0"` 置为 `"1"`，新出现的 `.vpk` 追加在末尾并置 `"1"`；
    /// - 已不存在或已被重命名为 `.vpk.disabled` 的旧 `.vpk` 条目予以剔除。
    pub fn reconcile_vpks(
        &mut self,
        on_disk_relative_vpks: &[String],
        activated_relative_vpks: &[String],
    ) {
        let normalized_on_disk: Vec<String> = on_disk_relative_vpks
            .iter()
            .map(|p| normalize_addonlist_key(p))
            .filter(|p| !p.is_empty())
            .collect();
        let normalized_activated: Vec<String> = activated_relative_vpks
            .iter()
            .map(|p| normalize_addonlist_key(p))
            .filter(|p| !p.is_empty())
            .collect();

        self.entries.retain(|(existing_key, _)| {
            !existing_key.to_lowercase().ends_with(".vpk")
                || normalized_on_disk
                    .iter()
                    .any(|disk| disk.to_lowercase() == existing_key.to_lowercase())
        });

        for (existing_key, enabled) in &mut self.entries {
            if normalized_activated
                .iter()
                .any(|act| act.to_lowercase() == existing_key.to_lowercase())
            {
                *enabled = true;
            }
        }

        for disk_vpk in normalized_on_disk {
            if !self
                .entries
                .iter()
                .any(|(existing, _)| existing.to_lowercase() == disk_vpk.to_lowercase())
            {
                self.entries.push((disk_vpk, true));
            }
        }
    }

    pub fn reconcile_enabled_vpks(&mut self, on_disk_relative_vpks: &[String]) {
        self.reconcile_vpks(on_disk_relative_vpks, &[]);
    }

    /// Reorders existing `.vpk` entries by priority (`prioritized_relative_vpks[0]` = highest priority,
    /// mounted at `m_VPKFiles[0]` to override entries below it) while preserving:
    /// - each entry's existing `"0"` / `"1"` checkbox state and original casing;
    /// - any unprioritized real `.vpk` entries in their relative order after prioritized VPKs;
    /// - non-`.vpk` unpacked addon directory entries in their relative order after real VPKs;
    /// - Dummy placeholder `.vpk` entries (`dummy_relative_vpks`) at the bottom.
    pub fn reorder_by_priority(
        &mut self,
        prioritized_relative_vpks: &[String],
        dummy_relative_vpks: &[String],
    ) {
        if prioritized_relative_vpks.is_empty() && dummy_relative_vpks.is_empty() {
            return;
        }
        let mut priority_rank: HashMap<String, usize> =
            HashMap::with_capacity(prioritized_relative_vpks.len());
        for (idx, raw) in prioritized_relative_vpks.iter().enumerate() {
            let norm = normalize_addonlist_key(raw).to_lowercase();
            if !norm.is_empty() {
                priority_rank.entry(norm).or_insert(idx);
            }
        }
        let dummy_set: HashSet<String> = dummy_relative_vpks
            .iter()
            .map(|raw| normalize_addonlist_key(raw).to_lowercase())
            .filter(|k| !k.is_empty())
            .collect();

        let mut prioritized: Vec<(usize, String, bool)> = Vec::new();
        let mut other_vpks: Vec<(String, bool)> = Vec::new();
        let mut unpacked_dirs: Vec<(String, bool)> = Vec::new();
        let mut dummy_vpks: Vec<(String, bool)> = Vec::new();

        for (key, enabled) in std::mem::take(&mut self.entries) {
            let folded = normalize_addonlist_key(&key).to_lowercase();
            if !folded.ends_with(".vpk") {
                unpacked_dirs.push((key, enabled));
            } else if dummy_set.contains(&folded) {
                dummy_vpks.push((key, enabled));
            } else if let Some(&rank) = priority_rank.get(&folded) {
                prioritized.push((rank, key, enabled));
            } else {
                other_vpks.push((key, enabled));
            }
        }

        prioritized.sort_by_key(|(rank, _, _)| *rank);

        let total = prioritized.len() + other_vpks.len() + unpacked_dirs.len() + dummy_vpks.len();
        let mut reordered = Vec::with_capacity(total);
        for (_, key, enabled) in prioritized {
            reordered.push((key, enabled));
        }
        reordered.extend(other_vpks);
        reordered.extend(unpacked_dirs);
        reordered.extend(dummy_vpks);
        self.entries = reordered;
    }
}

pub fn normalize_addonlist_key(raw: &str) -> String {
    let replaced = raw
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace('/', "\\");
    let mut out = String::with_capacity(replaced.len());
    let mut prev_backslash = false;
    for ch in replaced.chars() {
        if ch == '\\' {
            if !prev_backslash {
                out.push('\\');
                prev_backslash = true;
            }
        } else {
            out.push(ch);
            prev_backslash = false;
        }
    }
    out
}

pub(super) enum KvListToken {
    OpenBrace,
    CloseBrace,
    Atom(String),
}

pub(super) fn tokenize_addonlist_kv(content: &str) -> Vec<KvListToken> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut in_unquoted = false;
    let mut chars = content.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                // `engine.dll!LoadAddonListFile` uses `KeyValues("", 0, 0)` (`m_bHasEscapeSequences = 0`),
                // so `\` is literal and `"` unconditionally closes the token.
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_quotes = false;
            } else {
                current.push(ch);
            }
            continue;
        }

        if ch == '/' && chars.peek() == Some(&'/') {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            for c in chars.by_ref() {
                if c == '\n' {
                    break;
                }
            }
            continue;
        }

        if ch == '"' {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            in_quotes = true;
        } else if ch == '{' {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            tokens.push(KvListToken::OpenBrace);
        } else if ch == '}' {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            tokens.push(KvListToken::CloseBrace);
        } else if ch.is_whitespace() {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
        } else {
            current.push(ch);
            in_unquoted = true;
        }
    }

    if in_quotes || in_unquoted {
        tokens.push(KvListToken::Atom(current));
    }

    tokens
}
