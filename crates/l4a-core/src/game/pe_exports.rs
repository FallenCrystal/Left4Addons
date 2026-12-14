//! 远程 32 位模块（PE32 / `i686`）导出表解析器。
//!
//! 64 位宿主进程（`l4a-tauri.exe`）不能直接将自身的 `kernel32!LoadLibraryW` 地址传给
//! 32 位 WOW64 `left4dead2.exe` 的 `CreateRemoteThread`。本模块以纯字节读取闭包解析目标进程内
//! 32 位映像的 `IMAGE_EXPORT_DIRECTORY`（移植自 `L4Tweak/src/loader/pe_exports.cpp`）：
//! - 全程校验 `SizeOfImage` 边界；
//! - 拒绝非 PE32 (`IMAGE_FILE_MACHINE_I386` / `0x10B`) 映像；
//! - 显式拦截转发导出（`func_rva` 落在导出目录区间内时为 `"DLL.Symbol"` 字符串而非可执行代码）。

const IMAGE_DOS_SIGNATURE: u16 = 0x5A4D; // "MZ"
const IMAGE_NT_SIGNATURE: u32 = 0x0000_4550; // "PE\0\0"
const IMAGE_FILE_MACHINE_I386: u16 = 0x014C;
const IMAGE_NT_OPTIONAL_HDR32_MAGIC: u16 = 0x010B;
const MAX_EXPORTS: u32 = 65_536;
const MAX_EXPORT_NAME_LEN: usize = 256;

fn le_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn le_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

/// 通过 `read_at(rva, buf)` 在大小为 `image_size` 的已映射 PE32 映像中查找指定按名导出的函数 RVA。
pub fn find_pe32_export_rva(
    image_size: u32,
    export_name: &str,
    mut read_at: impl FnMut(u32, &mut [u8]) -> bool,
) -> Option<u32> {
    if export_name.is_empty() || image_size < 64 {
        return None;
    }

    let mut dos = [0u8; 64];
    if !read_at(0, &mut dos) {
        return None;
    }
    let e_magic = le_u16(&dos, 0);
    let e_lfanew = le_u32(&dos, 60) as i32;
    if e_magic != IMAGE_DOS_SIGNATURE || e_lfanew < 64 {
        return None;
    }
    let nt_offset = e_lfanew as u32;
    // IMAGE_NT_HEADERS32: Signature(4) + FileHeader(20) + OptionalHeader32(224) = 248 bytes
    if nt_offset > image_size || image_size - nt_offset < 248 {
        return None;
    }

    let mut nt = [0u8; 248];
    if !read_at(nt_offset, &mut nt) {
        return None;
    }
    let signature = le_u32(&nt, 0);
    let machine = le_u16(&nt, 4);
    let size_of_optional = le_u16(&nt, 20) as u32;
    let opt_magic = le_u16(&nt, 24);
    let header_size_of_image = le_u32(&nt, 80);
    let number_of_rva_and_sizes = le_u32(&nt, 116);
    if signature != IMAGE_NT_SIGNATURE
        || machine != IMAGE_FILE_MACHINE_I386
        || opt_magic != IMAGE_NT_OPTIONAL_HDR32_MAGIC
        || size_of_optional < 104
        || number_of_rva_and_sizes < 1
        || header_size_of_image < image_size
        || nt_offset
            .checked_add(24 + size_of_optional)
            .is_none_or(|end| end > image_size)
    {
        return None;
    }

    // OptionalHeader32 DataDirectory[0] (Export Directory) is at offset 24 + 96 = 120 inside IMAGE_NT_HEADERS32
    let export_dir_rva = le_u32(&nt, 120);
    let export_dir_size = le_u32(&nt, 124);
    if export_dir_rva == 0
        || export_dir_size < 40
        || export_dir_rva > image_size
        || export_dir_size > image_size - export_dir_rva
    {
        return None;
    }

    let mut exp = [0u8; 40];
    if !read_at(export_dir_rva, &mut exp) {
        return None;
    }
    let num_functions = le_u32(&exp, 20);
    let num_names = le_u32(&exp, 24);
    let addr_of_functions = le_u32(&exp, 28);
    let addr_of_names = le_u32(&exp, 32);
    let addr_of_ordinals = le_u32(&exp, 36);

    if num_functions == 0
        || num_names == 0
        || num_functions > MAX_EXPORTS
        || num_names > MAX_EXPORTS
        || addr_of_functions == 0
        || addr_of_names == 0
        || addr_of_ordinals == 0
        || addr_of_functions > image_size
        || addr_of_names > image_size
        || addr_of_ordinals > image_size
    {
        return None;
    }

    let target_bytes = export_name.as_bytes();
    for idx in 0..num_names {
        let name_entry_rva = addr_of_names.checked_add(idx.checked_mul(4)?)?;
        if name_entry_rva > image_size || image_size - name_entry_rva < 4 {
            return None;
        }
        let mut rva_buf = [0u8; 4];
        if !read_at(name_entry_rva, &mut rva_buf) {
            return None;
        }
        let name_rva = u32::from_le_bytes(rva_buf);
        if name_rva == 0 || name_rva >= image_size {
            continue;
        }

        let max_chunk = (image_size - name_rva).min(MAX_EXPORT_NAME_LEN as u32) as usize;
        if max_chunk == 0 {
            continue;
        }
        let mut name_buf = vec![0u8; max_chunk];
        let matched = if read_at(name_rva, &mut name_buf) {
            match name_buf.iter().position(|&b| b == 0) {
                Some(nul_pos) => &name_buf[..nul_pos] == target_bytes,
                None => false,
            }
        } else {
            // 跨页边界时逐字节回退读取
            let mut collected = Vec::with_capacity(target_bytes.len() + 1);
            let mut found_nul = false;
            for offset in 0..max_chunk {
                let mut byte = [0u8; 1];
                if !read_at(name_rva + offset as u32, &mut byte) {
                    break;
                }
                if byte[0] == 0 {
                    found_nul = true;
                    break;
                }
                collected.push(byte[0]);
            }
            found_nul && collected.as_slice() == target_bytes
        };
        if !matched {
            continue;
        }

        let ord_entry_rva = addr_of_ordinals.checked_add(idx.checked_mul(2)?)?;
        if ord_entry_rva > image_size || image_size - ord_entry_rva < 2 {
            return None;
        }
        let mut ord_buf = [0u8; 2];
        if !read_at(ord_entry_rva, &mut ord_buf) {
            return None;
        }
        let ordinal = u16::from_le_bytes(ord_buf) as u32;
        if ordinal >= num_functions {
            return None;
        }

        let fn_entry_rva = addr_of_functions.checked_add(ordinal.checked_mul(4)?)?;
        if fn_entry_rva > image_size || image_size - fn_entry_rva < 4 {
            return None;
        }
        if !read_at(fn_entry_rva, &mut rva_buf) {
            return None;
        }
        let fn_rva = u32::from_le_bytes(rva_buf);
        if fn_rva == 0 || fn_rva >= image_size {
            return None;
        }
        // 拒绝转发导出（落在导出表区间内的是转发字符串）
        if fn_rva >= export_dir_rva && fn_rva < export_dir_rva + export_dir_size {
            return None;
        }
        return Some(fn_rva);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_pe32_image() -> Vec<u8> {
        let mut img = vec![0u8; 0x2000];
        // DOS header
        img[0..2].copy_from_slice(&IMAGE_DOS_SIGNATURE.to_le_bytes());
        img[60..64].copy_from_slice(&0x80i32.to_le_bytes());

        // NT headers at 0x80
        let nt = 0x80usize;
        img[nt..nt + 4].copy_from_slice(&IMAGE_NT_SIGNATURE.to_le_bytes());
        img[nt + 4..nt + 6].copy_from_slice(&IMAGE_FILE_MACHINE_I386.to_le_bytes());
        img[nt + 20..nt + 22].copy_from_slice(&224u16.to_le_bytes()); // SizeOfOptionalHeader
        img[nt + 24..nt + 26].copy_from_slice(&IMAGE_NT_OPTIONAL_HDR32_MAGIC.to_le_bytes());
        img[nt + 80..nt + 84].copy_from_slice(&0x2000u32.to_le_bytes()); // SizeOfImage
        img[nt + 116..nt + 120].copy_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes

        // Export directory at 0x400, size 0x100
        img[nt + 120..nt + 124].copy_from_slice(&0x400u32.to_le_bytes());
        img[nt + 124..nt + 128].copy_from_slice(&0x100u32.to_le_bytes());

        let exp = 0x400usize;
        img[exp + 20..exp + 24].copy_from_slice(&2u32.to_le_bytes()); // NumberOfFunctions = 2
        img[exp + 24..exp + 28].copy_from_slice(&2u32.to_le_bytes()); // NumberOfNames = 2
        img[exp + 28..exp + 32].copy_from_slice(&0x600u32.to_le_bytes()); // AddressOfFunctions
        img[exp + 32..exp + 36].copy_from_slice(&0x620u32.to_le_bytes()); // AddressOfNames
        img[exp + 36..exp + 40].copy_from_slice(&0x640u32.to_le_bytes()); // AddressOfNameOrdinals

        // Function 0: real code RVA 0x1234; Function 1: forwarded RVA 0x450 (inside [0x400, 0x500))
        img[0x600..0x604].copy_from_slice(&0x1234u32.to_le_bytes());
        img[0x604..0x608].copy_from_slice(&0x0450u32.to_le_bytes());

        // Names at 0x700 and 0x720
        img[0x620..0x624].copy_from_slice(&0x700u32.to_le_bytes());
        img[0x624..0x628].copy_from_slice(&0x720u32.to_le_bytes());
        img[0x700..0x700 + b"LoadLibraryW\0".len()].copy_from_slice(b"LoadLibraryW\0");
        img[0x720..0x720 + b"ForwardedFn\0".len()].copy_from_slice(b"ForwardedFn\0");

        // Ordinals: 0, 1
        img[0x640..0x642].copy_from_slice(&0u16.to_le_bytes());
        img[0x642..0x644].copy_from_slice(&1u16.to_le_bytes());
        img
    }

    fn slice_reader(img: &[u8]) -> impl FnMut(u32, &mut [u8]) -> bool + '_ {
        move |rva: u32, dst: &mut [u8]| {
            let start = rva as usize;
            let end = start + dst.len();
            if end <= img.len() {
                dst.copy_from_slice(&img[start..end]);
                true
            } else {
                false
            }
        }
    }

    #[test]
    fn resolves_real_pe32_export_and_rejects_forwarded_or_64bit() {
        let img = build_synthetic_pe32_image();
        let len = img.len() as u32;
        assert_eq!(
            find_pe32_export_rva(len, "LoadLibraryW", slice_reader(&img)),
            Some(0x1234)
        );
        for name in ["ForwardedFn", "MissingFn"] {
            assert_eq!(find_pe32_export_rva(len, name, slice_reader(&img)), None);
        }
        for (offset, patch) in [
            (0x80 + 24, &0x020Bu16.to_le_bytes()[..]),
            (0x80 + 20, &96u16.to_le_bytes()[..]),
            (0x80 + 116, &0u32.to_le_bytes()[..]),
        ] {
            let mut mutated = img.clone();
            mutated[offset..offset + patch.len()].copy_from_slice(patch);
            assert_eq!(
                find_pe32_export_rva(mutated.len() as u32, "LoadLibraryW", slice_reader(&mutated)),
                None
            );
        }
    }
}
