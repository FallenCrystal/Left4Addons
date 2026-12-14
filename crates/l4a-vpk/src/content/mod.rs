mod inspectors;
mod rules;
mod tags;
#[cfg(test)]
mod tests;

use self::inspectors::{
    inspect_materials, inspect_models, inspect_resource, inspect_scripts, inspect_sound,
};
use self::rules::{
    dir_is_or_under, match_survivor_name, normalize_vpk_path_into, split_path_parts,
};
use self::tags::{Tag, TagSet};
use crate::dummy::is_dummy_archive;
use crate::reader::{parse_vpk, VpkReadError};
use std::path::Path;

#[derive(Default)]
pub(super) struct ContentSignals {
    targets: TagSet,
    direct_content: TagSet,
    bsp_count: usize,
    has_mode: bool,
    has_soundscript: bool,
    has_character_or_entity_model: bool,
    has_prop_model: bool,
    has_other_model: bool,
    has_audio: bool,
    has_music: bool,
    has_model_material: bool,
    has_world_texture: bool,
    has_ui_resource: bool,
    has_vgui_general: bool,
    has_vgui_companion: bool,
}

fn inspect_path(norm: &str, sig: &mut ContentSignals) {
    if norm.is_empty() {
        return;
    }
    let (dir, file, stem, ext) = split_path_parts(norm);
    if file == "addoninfo.txt" || file.starts_with("addonimage.") {
        return;
    }

    // 1. Missions / Maps / Modes
    if dir_is_or_under(dir, "missions") && ext == "txt" {
        return;
    }
    if dir_is_or_under(dir, "modes") && ext == "txt" {
        sig.has_mode = true;
        return;
    }
    if dir_is_or_under(dir, "maps") {
        if ext == "bsp" {
            sig.bsp_count += 1;
        }
        return;
    }

    // 2. Scripts & VScripts & Cfg
    if dir_is_or_under(dir, "scripts") {
        inspect_scripts(dir, file, stem, ext, sig);
        return;
    }
    if dir_is_or_under(dir, "cfg") && ext == "cfg" {
        sig.direct_content.insert(Tag::ContentScript);
        return;
    }

    // 3. Models & Animations
    if dir_is_or_under(dir, "models") {
        inspect_models(dir, stem, ext, sig);
        return;
    }

    // 4. Scenes & Expressions (Choreography / Animation)
    if dir_is_or_under(dir, "scenes") {
        if ext == "vcd" {
            sig.direct_content.insert(Tag::ContentAnimation);
            if let Some(sub) = dir.strip_prefix("scenes/") {
                let first = sub.split('/').next().unwrap_or("");
                if let Some(surv) = match_survivor_name(first) {
                    sig.targets.insert(surv);
                }
            }
        }
        return;
    }
    if dir_is_or_under(dir, "expressions") && ext == "vfe" {
        sig.direct_content.insert(Tag::ContentAnimation);
        return;
    }

    // 5. Sound & Music
    if dir_is_or_under(dir, "sound") {
        inspect_sound(dir, stem, ext, sig);
        return;
    }

    // 6. Particles
    if dir_is_or_under(dir, "particles") && ext == "pcf" {
        sig.direct_content.insert(Tag::ContentParticle);
        return;
    }

    // 7. Resource (Fonts, UI Layouts/Schemes, Localization/Captions)
    if dir_is_or_under(dir, "resource") {
        inspect_resource(dir, stem, ext, sig);
        return;
    }

    // 8. Media (Background Menu Videos)
    if dir_is_or_under(dir, "media") && matches!(ext, "bik" | "webm") {
        sig.direct_content.insert(Tag::ContentVideo);
        return;
    }

    // 9. Materials (Textures, Skybox, Color Correction, Flashlight, VGUI, Decals, Particles, Model Skins)
    if dir_is_or_under(dir, "materials") {
        inspect_materials(dir, stem, ext, sig);
    }
}

/// 根据 VPK 内部文件路径列表推断该组件修改的内容与目标实体，返回规范化、有序的标签 ID 列表。
///
/// 标签 ID 采用 `namespace:key` 形式（如 `survivor:rochelle`, `weapon:pump_shotgun`, `content:model`），
/// 由前端按当前语言及“武器地道简称”设置渲染为本地化标签文本。
pub fn detect_vpk_content_tags<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut sig = ContentSignals::default();
    let mut scratch = String::with_capacity(128);
    for raw in paths {
        normalize_vpk_path_into(raw, &mut scratch);
        if !scratch.is_empty() {
            inspect_path(&scratch, &mut sig);
        }
    }

    let is_campaign = sig.bsp_count >= 2;
    let is_map_pack = sig.bsp_count > 0;
    let has_any_model =
        sig.has_character_or_entity_model || sig.has_prop_model || sig.has_other_model;

    let mut tags = if is_map_pack {
        // Custom campaigns/maps normally bundle level props, textures, sounds, and finale VScripts;
        // avoid flooding campaign cards with generic asset tags unless they explicitly ship a mutation
        // or replace core entities (survivors/infected/weapons).
        sig.targets.retain_campaign_entities()
    } else {
        let mut set = TagSet(sig.targets.0 | sig.direct_content.0);
        if sig.has_character_or_entity_model || sig.has_other_model {
            set.insert(Tag::ContentModel);
        } else if sig.has_prop_model {
            set.insert(Tag::ContentProp);
        }
        if sig.has_audio || (sig.has_soundscript && !sig.has_music) {
            set.insert(Tag::ContentSound);
        }
        if sig.has_music {
            set.insert(Tag::ContentMusic);
        }
        if sig.has_world_texture || (sig.has_model_material && !has_any_model) {
            set.insert(Tag::ContentTexture);
        }
        if sig.has_ui_resource
            || sig.has_vgui_general
            || (sig.has_vgui_companion && !sig.has_character_or_entity_model)
        {
            set.insert(Tag::ContentUi);
        }
        set
    };

    if is_campaign {
        tags.insert(Tag::ContentCampaign);
    } else if is_map_pack {
        tags.insert(Tag::ContentMap);
    }
    if sig.has_mode {
        tags.insert(Tag::ContentMutation);
    }

    tags.into_vec()
}

/// 扫描单个磁盘 VPK 的目录树并推断内容标签；Dummy 占位包返回空列表。
pub fn inspect_vpk_content_tags(path: &Path) -> Result<Vec<String>, VpkReadError> {
    let mut archive = parse_vpk(path)?;
    if is_dummy_archive(path, &mut archive) {
        return Ok(Vec::new());
    }
    Ok(detect_vpk_content_tags(
        archive.entries.keys().map(String::as_str),
    ))
}
