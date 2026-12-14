use crate::error::CoreError;
use std::path::{Path, PathBuf};

/// Parses a user-supplied command line into `(program, args)` without invoking a shell.
///
/// Supports single-quoted (`'...'`) and double-quoted (`"..."`) segments while preserving
/// unquoted backslashes literally so Windows paths like `C:\Users\...\python.exe` work cleanly.
/// Inside double quotes, `2n` backslashes before `"` emit `n` backslashes and close the quote;
/// `2n+1` backslashes before `"` emit `n` backslashes and a literal `"`.
pub fn parse_command_line(raw: &str) -> Result<(String, Vec<String>), CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Config("未配置本地过滤启动命令".into()));
    }
    if trimmed.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err(CoreError::InvalidInput(
            "本地过滤启动命令不得包含换行或控制字符".into(),
        ));
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut current));
                in_token = false;
            }
            i += 1;
            continue;
        }

        in_token = true;
        if ch == '\'' {
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\'' {
                    closed = true;
                    i += 1;
                    break;
                }
                current.push(chars[i]);
                i += 1;
            }
            if !closed {
                return Err(CoreError::InvalidInput(
                    "本地过滤启动命令中存在未闭合的单引号".into(),
                ));
            }
        } else if ch == '"' {
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\\' {
                    let start = i;
                    while i < chars.len() && chars[i] == '\\' {
                        i += 1;
                    }
                    let count = i - start;
                    if i < chars.len() && chars[i] == '"' {
                        for _ in 0..(count / 2) {
                            current.push('\\');
                        }
                        if count % 2 == 1 {
                            current.push('"');
                            i += 1;
                        } else {
                            closed = true;
                            i += 1;
                            break;
                        }
                    } else {
                        for _ in 0..count {
                            current.push('\\');
                        }
                    }
                } else if chars[i] == '"' {
                    closed = true;
                    i += 1;
                    break;
                } else {
                    current.push(chars[i]);
                    i += 1;
                }
            }
            if !closed {
                return Err(CoreError::InvalidInput(
                    "本地过滤启动命令中存在未闭合的双引号".into(),
                ));
            }
        } else {
            current.push(ch);
            i += 1;
        }
    }

    if in_token {
        tokens.push(current);
    }

    let mut iter = tokens.into_iter();
    let Some(program) = iter.next().filter(|p| !p.trim().is_empty()) else {
        return Err(CoreError::Config("未配置本地过滤启动命令".into()));
    };
    Ok((program, iter.collect()))
}

pub fn validate_working_dir(raw: Option<&str>) -> Result<Option<PathBuf>, CoreError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err(CoreError::InvalidInput(
            "工作目录路径不得包含换行或控制字符".into(),
        ));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_dir() {
        return Err(CoreError::NotFound(format!(
            "本地过滤工作目录不存在: {}",
            path.display()
        )));
    }
    Ok(Some(path))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StdioLaunchSpec {
    pub(super) command: String,
    pub(super) working_dir: Option<String>,
}

impl StdioLaunchSpec {
    pub(super) fn from_raw(command: &str, working_dir: Option<&str>) -> Option<Self> {
        let cmd = command.trim();
        if cmd.is_empty() {
            return None;
        }
        let cwd = working_dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Some(Self {
            command: cmd.to_string(),
            working_dir: cwd,
        })
    }

    pub(super) fn resolve(&self) -> Result<(String, Vec<String>, Option<PathBuf>), CoreError> {
        let (program, args) = parse_command_line(&self.command)?;
        let cwd = validate_working_dir(self.working_dir.as_deref())?;
        Ok((program, args, cwd))
    }
}

pub(super) fn resolve_spawn_program(program: &str, cwd: Option<&Path>) -> PathBuf {
    let p = Path::new(program);
    if let Some(dir) = cwd {
        if p.is_relative() && (program.contains('/') || program.contains('\\')) {
            return dir.join(p);
        }
    }
    p.to_path_buf()
}
