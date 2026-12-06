//! Pure x86 (32-bit) instruction-slice decoders used by `source_sdk` to structurally
//! introspect `server.dll` model-invalidation routines without hardcoded RVAs.
//!
//! Kept pointer-width-independent so `cargo test` on 64-bit hosts verifies every
//! byte-pattern decoder and safety check against real L4D2 `server.dll` prologues.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DecodedInvalidateMdlCache {
    pub g_ent_list_va: u32,
    pub next_ent_va: u32,
    pub cbase_entity_rtti_va: u32,
    pub cbase_animating_rtti_va: u32,
    pub rt_dynamic_cast_va: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DecodedBoneCacheDestroy {
    pub bone_cache_handle_offset: usize,
    pub studio_destroy_bone_cache_va: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DecodedFollowerSolidSync {
    pub collision_offset: usize,
    pub solid_flags_entity_offset: usize,
    pub set_solid_flags_va: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DecodedPropBoneFollowers {
    pub bone_follower_mgr_offset: usize,
    pub destroy_bone_followers_va: u32,
    pub create_bone_followers_va: u32,
    pub solid_sync: Option<DecodedFollowerSolidSync>,
}

#[inline]
pub(crate) fn va32_in_bounds(va: u32, len: u32, bounds: (u32, u32)) -> bool {
    let (base, size) = bounds;
    va >= base && len <= size && (va - base) <= size - len
}

#[inline]
fn read_u32_le(slice: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = slice.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

#[inline]
fn read_i32_le(slice: &[u8], off: usize) -> Option<i32> {
    let bytes: [u8; 4] = slice.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

#[inline]
fn decode_e8_rel32(fn_va: u32, code: &[u8], call_off: usize, bounds: (u32, u32)) -> Option<u32> {
    if *code.get(call_off)? != 0xE8 {
        return None;
    }
    let rel = read_i32_le(code, call_off + 1)?;
    let next_ip = fn_va.checked_add(call_off as u32)?.checked_add(5)?;
    let target = next_ip.wrapping_add(rel as u32);
    va32_in_bounds(target, 8, bounds).then_some(target)
}

/// Decodes `CServerGameDLL::InvalidateMdlCache` (`ServerGameDLL005` slot 34, `+0x88`):
/// - `6A 00 B9 <gEntList> E8 <NextEnt>` (`gEntList.NextEnt(NULL)`)
/// - `6A 00 68 <CBaseAnimating RTTI> 68 <CBaseEntity RTTI> 6A 00 <50..=57> E8 <__RTDynamicCast>`
///   followed shortly by `83 C4 14` (`add esp, 0x14`, confirming 5-arg `cdecl`).
pub(crate) fn decode_server_invalidate_mdl_cache(
    fn_va: u32,
    code: &[u8],
    bounds: (u32, u32),
) -> Option<DecodedInvalidateMdlCache> {
    let scan_end = code.len().min(0x60);
    let mut ent_anchor = None;
    let mut after_first = 0usize;

    for off in 0..scan_end.saturating_sub(12) {
        if code[off] == 0x6A && code[off + 1] == 0x00 && code[off + 2] == 0xB9 {
            let g_ent_list_va = read_u32_le(code, off + 3)?;
            if !g_ent_list_va.is_multiple_of(4) || !va32_in_bounds(g_ent_list_va, 0x20, bounds) {
                continue;
            }
            if let Some(next_ent_va) = decode_e8_rel32(fn_va, code, off + 7, bounds) {
                ent_anchor = Some((g_ent_list_va, next_ent_va));
                after_first = off + 12;
                break;
            }
        }
    }

    let (g_ent_list_va, next_ent_va) = ent_anchor?;

    for off in after_first..scan_end.saturating_sub(20) {
        // `push 0` / `push anim_rtti` / `push ent_rtti` / `push 0` / `push <reg>` / `call __RTDynamicCast`
        if code[off] != 0x6A
            || code[off + 1] != 0x00
            || code[off + 2] != 0x68
            || code[off + 7] != 0x68
            || code[off + 12] != 0x6A
            || code[off + 13] != 0x00
            || !(0x50..=0x57).contains(&code[off + 14])
        {
            continue;
        }

        let cbase_animating_rtti_va = read_u32_le(code, off + 3)?;
        let cbase_entity_rtti_va = read_u32_le(code, off + 8)?;
        if !cbase_animating_rtti_va.is_multiple_of(4)
            || !cbase_entity_rtti_va.is_multiple_of(4)
            || cbase_animating_rtti_va == cbase_entity_rtti_va
            || !va32_in_bounds(cbase_animating_rtti_va, 0x20, bounds)
            || !va32_in_bounds(cbase_entity_rtti_va, 0x20, bounds)
        {
            continue;
        }

        let Some(rt_dynamic_cast_va) = decode_e8_rel32(fn_va, code, off + 15, bounds) else {
            continue;
        };

        // Verify 5-argument cdecl cleanup `add esp, 0x14` (`83 C4 14`) within 8 bytes after the call.
        let post = off + 20;
        let post_end = (post + 8).min(code.len()).saturating_sub(3);
        let has_cdecl_cleanup =
            (post..=post_end).any(|k| code.get(k..k + 3) == Some(&[0x83, 0xC4, 0x14]));
        if !has_cdecl_cleanup {
            continue;
        }

        return Some(DecodedInvalidateMdlCache {
            g_ent_list_va,
            next_ent_va,
            cbase_entity_rtti_va,
            cbase_animating_rtti_va,
            rt_dynamic_cast_va,
        });
    }

    None
}

/// Decodes `Studio_DestroyBoneCache(m_boneCacheHandle)` and `m_boneCacheHandle = 0` from
/// `CBaseAnimating::SetModel` (`slot 27`, `+0x6C`, `server.dll+0x389FB..+0x38A13`):
/// - `8B <modrm: reg, [base_reg + disp32]>`
/// - `<50 + reg>` (`push reg`)
/// - `E8 <rel32>` (`call Studio_DestroyBoneCache`)
/// - within 16 bytes: `C7 <0x80 | base_reg> <same_disp32> 00 00 00 00` (`mov dword ptr [base_reg + disp32], 0`)
pub(crate) fn decode_set_model_bone_cache_destroy(
    fn_va: u32,
    code: &[u8],
    bounds: (u32, u32),
) -> Option<DecodedBoneCacheDestroy> {
    let scan_end = code.len().min(0x120);
    for off in 0..scan_end.saturating_sub(22) {
        if code[off] != 0x8B {
            continue;
        }
        let modrm = code[off + 1];
        if (modrm & 0xC0) != 0x80 {
            continue;
        }
        let base_reg = modrm & 0x07;
        if base_reg == 0x04 {
            // SIB byte (ESP-based) not expected for `this` register.
            continue;
        }
        let arg_reg = (modrm >> 3) & 0x07;
        let disp = read_u32_le(code, off + 2)? as usize;
        if !(0x100..=0x4000).contains(&disp) || !disp.is_multiple_of(4) {
            continue;
        }
        if code[off + 6] != (0x50 + arg_reg) {
            continue;
        }
        let Some(destroy_va) = decode_e8_rel32(fn_va, code, off + 7, bounds) else {
            continue;
        };

        let after_call = off + 12;
        let zero_limit = (after_call + 16).min(code.len()).saturating_sub(10);
        for z in after_call..=zero_limit {
            if code.get(z)? == &0xC7
                && code.get(z + 1)? == &(0x80 | base_reg)
                && read_u32_le(code, z + 2)? as usize == disp
                && read_u32_le(code, z + 6)? == 0
            {
                return Some(DecodedBoneCacheDestroy {
                    bone_cache_handle_offset: disp,
                    studio_destroy_bone_cache_va: destroy_va,
                });
            }
        }
    }
    None
}

/// Decodes `CDynamicProp::m_BoneFollowerManager` (`+0x1598`), `CBoneFollowerManager::DestroyBoneFollowers`,
/// `CDynamicProp::CreateBoneFollowers`, and optional `CBoneFollower` `FSOLID_NOT_SOLID` sync offsets
/// by cross-checking `CDynamicProp::UpdateOnRemove` (`slot 115`) against `CDynamicProp::CreateVPhysics` (`slot 163`).
pub(crate) fn decode_dynamic_prop_bone_followers(
    upd_remove_va: u32,
    upd_remove_code: &[u8],
    create_vphys_va: u32,
    create_vphys_code: &[u8],
    bounds: (u32, u32),
) -> Option<DecodedPropBoneFollowers> {
    // 1. `CDynamicProp::UpdateOnRemove`: `lea ecx, [base_reg + mgr_off]; call DestroyBoneFollowers`
    let upd_end = upd_remove_code.len().min(0x28);
    let mut destroy_match = None;
    for off in 0..upd_end.saturating_sub(11) {
        if upd_remove_code[off] != 0x8D {
            continue;
        }
        let modrm = upd_remove_code[off + 1];
        // `mod == 0b10`, `reg == ECX (1)`, `rm != ESP (4)` -> `(modrm & 0xF8) == 0x88`
        if (modrm & 0xF8) != 0x88 || (modrm & 0x07) == 0x04 {
            continue;
        }
        let mgr_off = read_u32_le(upd_remove_code, off + 2)? as usize;
        if !(0x400..=0x4000).contains(&mgr_off) || !mgr_off.is_multiple_of(4) {
            continue;
        }
        if let Some(destroy_va) = decode_e8_rel32(upd_remove_va, upd_remove_code, off + 6, bounds) {
            destroy_match = Some((mgr_off, destroy_va));
            break;
        }
    }
    let (bone_follower_mgr_offset, destroy_bone_followers_va) = destroy_match?;

    // 2. `CDynamicProp::CreateVPhysics`: `call CreateBoneFollowers; cmp dword ptr [reg + mgr_off], 0`
    let vphys_end = create_vphys_code.len().min(0xE0);
    let mut create_bone_followers_va = None;
    let mut after_create_call = 0usize;
    for off in 0..vphys_end.saturating_sub(12) {
        let Some(cand_va) = decode_e8_rel32(create_vphys_va, create_vphys_code, off, bounds) else {
            continue;
        };
        let cmp_off = off + 5;
        if create_vphys_code.get(cmp_off) == Some(&0x83)
            && (0xB8..=0xBF).contains(create_vphys_code.get(cmp_off + 1)?)
            && (create_vphys_code[cmp_off + 1] & 0x07) != 0x04
            && read_u32_le(create_vphys_code, cmp_off + 2)? as usize == bone_follower_mgr_offset
            && create_vphys_code.get(cmp_off + 6) == Some(&0x00)
        {
            create_bone_followers_va = Some(cand_va);
            after_create_call = cmp_off + 7;
            break;
        }
    }
    let create_bone_followers_va = create_bone_followers_va?;

    // 3. Optional `CBoneFollower` `FSOLID_NOT_SOLID (0x04)` sync pattern in `CreateVPhysics`:
    //    `0F B7 81 <solid_flags_off> / 81 C1 <collision_off> / 83 C8 04 / 50 / E8 <SetSolidFlags>`
    let mut solid_sync = None;
    for off in after_create_call..vphys_end.saturating_sub(22) {
        if create_vphys_code.get(off..off + 3) == Some(&[0x0F, 0xB7, 0x81])
            && create_vphys_code.get(off + 7..off + 9) == Some(&[0x81, 0xC1])
            && create_vphys_code.get(off + 13..off + 17) == Some(&[0x83, 0xC8, 0x04, 0x50])
        {
            let solid_flags_entity_offset = read_u32_le(create_vphys_code, off + 3)? as usize;
            let collision_offset = read_u32_le(create_vphys_code, off + 9)? as usize;
            if (0x80..=0x800).contains(&collision_offset)
                && collision_offset.is_multiple_of(4)
                && solid_flags_entity_offset > collision_offset
                && (solid_flags_entity_offset - collision_offset) <= 0x80
            {
                if let Some(set_solid_flags_va) =
                    decode_e8_rel32(create_vphys_va, create_vphys_code, off + 17, bounds)
                {
                    solid_sync = Some(DecodedFollowerSolidSync {
                        collision_offset,
                        solid_flags_entity_offset,
                        set_solid_flags_va,
                    });
                    break;
                }
            }
        }
    }

    Some(DecodedPropBoneFollowers {
        bone_follower_mgr_offset,
        destroy_bone_followers_va,
        create_bone_followers_va,
        solid_sync,
    })
}

/// Confirms `CDynamicProp::CreateBoneFollowers` itself checks `cmp dword ptr [reg + mgr_off], 0`
/// in its opening basic block (`server.dll+0x1969D7`).
pub(crate) fn verify_create_bone_followers_prologue(code: &[u8], expected_mgr_off: usize) -> bool {
    let end = code.len().min(0x20);
    for off in 0..end.saturating_sub(7) {
        if code[off] == 0x83
            && (0xB8..=0xBF).contains(&code[off + 1])
            && (code[off + 1] & 0x07) != 0x04
            && read_u32_le(code, off + 2) == Some(expected_mgr_off as u32)
            && code[off + 6] == 0x00
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SRV_BASE: u32 = 0x2DA9_0000;
    const TEST_SRV_SIZE: u32 = 0x0098_2000;
    const TEST_BOUNDS: (u32, u32) = (TEST_SRV_BASE, TEST_SRV_SIZE);

    #[test]
    fn decodes_real_l4d2_invalidate_mdl_cache_prologue() {
        // Exact bytes from L4D2 `server.dll+0x0F29F0` (`L4D2-20261206-105448101-39116.dmp`, base `0x2DA90000`).
        let raw: [u8; 64] = [
            0x53, 0x6A, 0x00, 0xB9, 0x60, 0x07, 0x27, 0x2E, 0xE8, 0x43, 0x19, 0xFC, 0xFF, 0x8B,
            0xD8, 0x85, 0xDB, 0x0F, 0x84, 0x7C, 0x00, 0x00, 0x00, 0x56, 0x57, 0x8D, 0xA4, 0x24,
            0x00, 0x00, 0x00, 0x00, 0x6A, 0x00, 0x68, 0xEC, 0xA1, 0x1D, 0x2E, 0x68, 0xD0, 0xA1,
            0x1D, 0x2E, 0x6A, 0x00, 0x53, 0xE8, 0x4A, 0xB9, 0x46, 0x00, 0x8B, 0xF8, 0x83, 0xC4,
            0x14, 0x85, 0xFF, 0x74, 0x43, 0x8B, 0xCF, 0xE8,
        ];
        let fn_va = TEST_SRV_BASE + 0x0F_29F0;
        let decoded = decode_server_invalidate_mdl_cache(fn_va, &raw, TEST_BOUNDS)
            .expect("should decode InvalidateMdlCache");

        assert_eq!(decoded.g_ent_list_va, TEST_SRV_BASE + 0x7E_0760);
        assert_eq!(decoded.next_ent_va, TEST_SRV_BASE + 0x0B_4340);
        assert_eq!(decoded.cbase_animating_rtti_va, TEST_SRV_BASE + 0x74_A1EC);
        assert_eq!(decoded.cbase_entity_rtti_va, TEST_SRV_BASE + 0x74_A1D0);
        assert_eq!(decoded.rt_dynamic_cast_va, TEST_SRV_BASE + 0x55_E36E);

        // Reject if cdecl `add esp, 0x14` stack cleanup is absent/corrupted.
        let mut bad_cleanup = raw;
        bad_cleanup[56] = 0x10;
        assert!(decode_server_invalidate_mdl_cache(fn_va, &bad_cleanup, TEST_BOUNDS).is_none());

        // Reject if call targets fall outside `server.dll` image bounds.
        assert!(
            decode_server_invalidate_mdl_cache(fn_va, &raw, (TEST_SRV_BASE, 0x10_0000)).is_none()
        );
    }

    #[test]
    fn decodes_real_l4d2_set_model_bone_cache_destroy() {
        // Exact excerpt from `CBaseAnimating::SetModel` (`server.dll+0x0389F8..+0x038A20`),
        // including MSVC's two scheduled `push ebx; push esi` bytes between `call` and `mov [esi+0x50c], 0`.
        let raw: [u8; 32] = [
            0x83, 0xC4, 0x0C, // add esp, 0xc
            0x8B, 0x8E, 0x0C, 0x05, 0x00, 0x00, // mov ecx, [esi + 0x50c]
            0x51, // push ecx
            0xE8, 0xB9, 0x88, 0x49, 0x00, // call Studio_DestroyBoneCache (+0x4d12c0)
            0x53, 0x56, // push ebx; push esi
            0xC7, 0x86, 0x0C, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, // mov dword ptr [esi + 0x50c], 0
            0xE8, 0xB8, 0x3E, 0x1D, 0x00,
        ];
        let fn_va = TEST_SRV_BASE + 0x03_89F8;
        let decoded = decode_set_model_bone_cache_destroy(fn_va, &raw, TEST_BOUNDS)
            .expect("should decode Studio_DestroyBoneCache and m_boneCacheHandle");

        assert_eq!(decoded.bone_cache_handle_offset, 0x50C);
        assert_eq!(
            decoded.studio_destroy_bone_cache_va,
            TEST_SRV_BASE + 0x4D_12C0
        );

        // Reject if the zeroing write targets a different member offset than the load.
        let mut mismatched_off = raw;
        mismatched_off[19] = 0x10;
        assert!(decode_set_model_bone_cache_destroy(fn_va, &mismatched_off, TEST_BOUNDS).is_none());
    }

    #[test]
    fn decodes_real_l4d2_dynamic_prop_bone_follower_routines() {
        // Exact bytes from `CDynamicProp::UpdateOnRemove` (`server.dll+0x196B00`).
        let upd_remove: [u8; 24] = [
            0x56, 0x8B, 0xF1, // push esi; mov esi, ecx
            0x8D, 0x8E, 0x98, 0x15, 0x00, 0x00, // lea ecx, [esi + 0x1598]
            0xE8, 0x12, 0x87, 0xFA, 0xFF, // call DestroyBoneFollowers (+0x13f220)
            0x8B, 0x86, 0xE8, 0x13, 0x00, 0x00, 0x8B, 0x50, 0x7C, 0x8D,
        ];

        // Exact excerpt from `CDynamicProp::CreateVPhysics` (`server.dll+0x19B91D..+0x19B9A1`).
        let mut create_vphys = vec![0x90u8; 0x3D];
        create_vphys.extend_from_slice(&[
            0x57, 0x8B, 0xCE, // push edi; mov ecx, esi (+0x19b91d)
            0xE8, 0xAB, 0xB0, 0xFF, 0xFF, // call CreateBoneFollowers (+0x1969d0)
            0x83, 0xBE, 0x98, 0x15, 0x00, 0x00, 0x00, // cmp dword ptr [esi + 0x1598], 0
            0x8D, 0xBE, 0x98, 0x15, 0x00, 0x00, // lea edi, [esi + 0x1598]
        ]);
        create_vphys.extend_from_slice(&[0x90u8; 0x54]); // +0x19b932..+0x19b986
        create_vphys.extend_from_slice(&[
            0x0F, 0xB7, 0x81, 0xA0, 0x01, 0x00, 0x00, // movzx eax, word ptr [ecx + 0x1a0]
            0x81, 0xC1, 0x80, 0x01, 0x00, 0x00, // add ecx, 0x180
            0x83, 0xC8, 0x04, // or eax, 0x4
            0x50, // push eax
            0xE8, 0x84, 0x84, 0xEF, 0xFF, // call SetSolidFlags (+0x093e20)
            0x46, 0x3B, 0x37,
        ]);

        // Exact prologue from `CDynamicProp::CreateBoneFollowers` (`server.dll+0x1969D0`).
        let create_bf_prologue: [u8; 20] = [
            0x55, 0x8B, 0xEC, 0x51, 0x57, 0x8B, 0xF9, 0x83, 0xBF, 0x98, 0x15, 0x00, 0x00, 0x00,
            0x0F, 0x85, 0x0C, 0x01, 0x00, 0x00,
        ];

        let decoded = decode_dynamic_prop_bone_followers(
            TEST_SRV_BASE + 0x19_6B00,
            &upd_remove,
            TEST_SRV_BASE + 0x19_B8E0,
            &create_vphys,
            TEST_BOUNDS,
        )
        .expect("should decode CDynamicProp bone-follower routines");

        assert_eq!(decoded.bone_follower_mgr_offset, 0x1598);
        assert_eq!(decoded.destroy_bone_followers_va, TEST_SRV_BASE + 0x13_F220);
        assert_eq!(decoded.create_bone_followers_va, TEST_SRV_BASE + 0x19_69D0);
        let sync = decoded.solid_sync.expect("should decode FollowerSolidSync");
        assert_eq!(sync.collision_offset, 0x180);
        assert_eq!(sync.solid_flags_entity_offset, 0x1A0);
        assert_eq!(sync.set_solid_flags_va, TEST_SRV_BASE + 0x09_3E20);

        assert!(verify_create_bone_followers_prologue(
            &create_bf_prologue,
            decoded.bone_follower_mgr_offset
        ));
        assert!(!verify_create_bone_followers_prologue(
            &create_bf_prologue,
            0x159C
        ));

        // Reject if UpdateOnRemove and CreateVPhysics disagree on `m_BoneFollowerManager` offset.
        let mut mismatched_upd = upd_remove;
        mismatched_upd[5] = 0x9C;
        assert!(decode_dynamic_prop_bone_followers(
            TEST_SRV_BASE + 0x19_6B00,
            &mismatched_upd,
            TEST_SRV_BASE + 0x19_B8E0,
            &create_vphys,
            TEST_BOUNDS,
        )
        .is_none());
    }
}
