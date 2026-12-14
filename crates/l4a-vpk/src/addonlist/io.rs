use super::encoding::{decode_addonlist_bytes_with_codec, system_ansi_codec, AnsiCodec};
use super::{normalize_addonlist_key, AddonListFile, AddonListSource};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

impl AddonListFile {
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::read_with_probe(path, |_| false)
    }

    pub fn read_with_probe<F>(path: &Path, key_exists: F) -> io::Result<Self>
    where
        F: Fn(&str) -> bool,
    {
        Ok(match Self::read_source_with_probe(path, key_exists)? {
            Some(source) => Self::parse(&source.text),
            None => Self::default(),
        })
    }

    pub fn read_source(path: &Path) -> io::Result<Option<AddonListSource>> {
        Self::read_source_with_probe(path, |_| false)
    }

    pub fn read_source_with_probe<F>(
        path: &Path,
        key_exists: F,
    ) -> io::Result<Option<AddonListSource>>
    where
        F: Fn(&str) -> bool,
    {
        let raw_bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let codec = system_ansi_codec();
        let text = decode_addonlist_bytes_with_codec(&raw_bytes, &codec, &key_exists)?;
        Ok(Some(AddonListSource { text, raw_bytes }))
    }

    pub fn serialize_for_disk(&self) -> Vec<u8> {
        let codec = system_ansi_codec();
        self.serialize_with_codec(&codec)
    }

    pub(super) fn serialize_with_codec<C: AnsiCodec>(&self, codec: &C) -> Vec<u8> {
        if !codec.is_non_utf8() {
            return self.serialize().into_bytes();
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"\"AddonList\"\n{\n");
        for (key, enabled) in &self.entries {
            // `engine.dll!LoadAddonListFile` (+0x17E2E0) reads raw `CP_ACP` 8-bit keys without
            // escape sequences (`m_bHasEscapeSequences = 0`), matching `FindFirstFileA` output.
            let sanitized = key.replace(['"', '\0'], "");
            let flag = if *enabled { b"1" } else { b"0" };
            out.extend_from_slice(b"\t\"");
            if sanitized.is_ascii() {
                out.extend_from_slice(sanitized.as_bytes());
            } else if let Some(acp_bytes) = codec.encode_strict(&sanitized) {
                out.extend_from_slice(&acp_bytes);
            } else {
                // Keep characters outside the active ANSI code page as UTF-8 instead of
                // corrupting them into `?` placeholders.
                out.extend_from_slice(sanitized.as_bytes());
            }
            out.extend_from_slice(b"\"\t\t\"");
            out.extend_from_slice(flag);
            out.extend_from_slice(b"\"\n");
        }
        out.extend_from_slice(b"}\n");
        out
    }

    pub fn sync_file(path: &Path, on_disk_relative_vpks: &[String]) -> io::Result<()> {
        Self::sync_file_selective(path, on_disk_relative_vpks, &[])
    }

    pub fn sync_file_selective(
        path: &Path,
        on_disk_relative_vpks: &[String],
        activated_relative_vpks: &[String],
    ) -> io::Result<()> {
        let on_disk_lower: HashSet<String> = on_disk_relative_vpks
            .iter()
            .map(|p| normalize_addonlist_key(p).to_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        let mut list =
            Self::read_with_probe(path, |key| on_disk_lower.contains(&key.to_lowercase()))?;
        list.reconcile_vpks(on_disk_relative_vpks, activated_relative_vpks);
        list.write(path)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        self.stage_write(path)?.persist(path)?;
        Ok(())
    }

    pub fn write_if_unchanged(&self, path: &Path, original: Option<&[u8]>) -> io::Result<()> {
        let Some(original) = original else {
            self.stage_write(path)?.persist_noclobber(path)?;
            return Ok(());
        };
        #[cfg(windows)]
        {
            self.write_locked(path, original)
        }
        #[cfg(not(windows))]
        {
            let temporary = self.stage_write(path)?;
            let current = match fs::read(path) {
                Ok(bytes) => Some(bytes),
                Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                Err(err) => return Err(err),
            };
            if current.as_deref() != Some(original) {
                return Err(io::Error::other(
                    "addonlist.txt changed during synchronization",
                ));
            }
            temporary.persist(path)?;
            Ok(())
        }
    }

    #[cfg(windows)]
    fn write_locked(&self, path: &Path, original: &[u8]) -> io::Result<()> {
        use std::io::{Read, Seek, Write};
        use std::os::windows::fs::OpenOptionsExt;

        // Hold the same handle for validation and writing so the game cannot save
        // a checkbox or replace the file between the two operations.
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(path)?;
        let mut current = Vec::new();
        file.read_to_end(&mut current)?;
        if current != original {
            return Err(io::Error::other(
                "addonlist.txt changed during synchronization",
            ));
        }
        let new_content = self.serialize_for_disk();
        if new_content == current {
            return Ok(());
        }
        Self::write_with_recovery_copy(path, &current, &new_content, |content| {
            file.rewind()?;
            file.write_all(content)?;
            file.set_len(content.len() as u64)?;
            file.sync_all()
        })
    }

    #[cfg(windows)]
    pub(super) fn write_with_recovery_copy(
        path: &Path,
        original: &[u8],
        updated: &[u8],
        mut write: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        use std::io::Write;

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut backup = tempfile::Builder::new()
            .prefix("addonlist.txt.l4a-backup-")
            .tempfile_in(parent)?;
        backup.write_all(original)?;
        backup.as_file().sync_all()?;
        let (backup_file, backup_path) = backup.keep()?;
        drop(backup_file);

        let result = write(updated);
        if let Err(error) = &result {
            write(original).map_err(|restore_error| {
                io::Error::other(format!(
                    "addonlist.txt write failed ({error}) and restoring it failed ({restore_error}). The original is saved at {}",
                    backup_path.display()
                ))
            })?;
        }
        let _ = fs::remove_file(backup_path);
        result
    }

    fn stage_write(&self, path: &Path) -> io::Result<tempfile::NamedTempFile> {
        use std::io::Write;

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(&self.serialize_for_disk())?;
        Ok(temporary)
    }
}
