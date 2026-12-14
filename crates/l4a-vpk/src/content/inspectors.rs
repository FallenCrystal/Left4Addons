use super::rules::{
    dir_is_or_under, exact_or_prefix, match_bacteria_stem, match_infected_stem,
    match_special_infected_token, match_survivor_in_stem, match_survivor_name,
    match_vgui_weapon_icon, match_weapon_material_path, match_weapon_or_item_key,
    match_weapon_or_item_model, match_weapon_script, strip_dir_prefix,
};
use super::tags::Tag;
use super::ContentSignals;

#[inline]
fn record_model_or_anim(sig: &mut ContentSignals, is_anim: bool) {
    if is_anim {
        sig.direct_content.insert(Tag::ContentAnimation);
    } else {
        sig.has_character_or_entity_model = true;
    }
}

pub(super) fn inspect_scripts(
    dir: &str,
    file: &str,
    stem: &str,
    ext: &str,
    sig: &mut ContentSignals,
) {
    if dir_is_or_under(dir, "scripts/vscripts") {
        if matches!(ext, "nut" | "nuc") {
            sig.direct_content.insert(Tag::ContentVscript);
        }
        return;
    }
    if file == "hudlayout.res" || stem.starts_with("hudanimations") {
        sig.has_ui_resource = true;
        return;
    }
    if matches!(ext, "txt" | "res")
        && (stem.starts_with("game_sounds")
            || stem.starts_with("level_sounds")
            || stem.starts_with("soundscapes")
            || stem.starts_with("soundmixers"))
    {
        sig.has_soundscript = true;
        return;
    }
    if ext == "txt" {
        if let Some(target) = match_weapon_script(dir, stem) {
            sig.targets.insert(target);
            sig.direct_content.insert(Tag::ContentScript);
            return;
        }
    }
    if matches!(ext, "txt" | "res" | "cfg") {
        sig.direct_content.insert(Tag::ContentScript);
    }
}

pub(super) fn inspect_models(dir: &str, stem: &str, ext: &str, sig: &mut ContentSignals) {
    let is_anim_ext = ext == "ani";
    if !is_anim_ext && !matches!(ext, "mdl" | "vvd" | "vtx" | "phy") {
        return;
    }

    if dir_is_or_under(dir, "models/survivors") {
        if let Some(surv) = match_survivor_in_stem(stem) {
            sig.targets.insert(surv);
        }
        record_model_or_anim(
            sig,
            is_anim_ext || stem.starts_with("anim_") || stem.starts_with("gestures_"),
        );
        return;
    }
    if dir_is_or_under(dir, "models/weapons/arms") {
        if let Some(surv) = match_survivor_in_stem(stem) {
            sig.targets.insert(surv);
        }
        record_model_or_anim(sig, is_anim_ext);
        return;
    }
    if dir_is_or_under(dir, "models/infected") {
        if let Some(inf) = match_infected_stem(stem) {
            sig.targets.insert(inf);
        } else if dir_is_or_under(dir, "models/infected/limbs")
            || dir_is_or_under(dir, "models/infected/gibs")
        {
            sig.targets.insert(Tag::InfectedCommon);
        }
        record_model_or_anim(sig, is_anim_ext || stem.starts_with("anim_"));
        return;
    }
    if stem.starts_with("v_claw_") {
        if let Some(inf) = match_infected_stem(stem) {
            sig.targets.insert(inf);
        }
        record_model_or_anim(sig, is_anim_ext);
        return;
    }
    if let Some(target) = match_weapon_or_item_model(dir, stem) {
        sig.targets.insert(target);
        record_model_or_anim(sig, is_anim_ext);
        return;
    }
    if is_anim_ext {
        sig.direct_content.insert(Tag::ContentAnimation);
    } else if dir_is_or_under(dir, "models/props") || dir.starts_with("models/props_") {
        sig.has_prop_model = true;
    } else {
        sig.has_other_model = true;
    }
}

pub(super) fn inspect_sound(dir: &str, stem: &str, ext: &str, sig: &mut ContentSignals) {
    if !matches!(ext, "wav" | "mp3" | "ogg") {
        return;
    }
    if dir_is_or_under(dir, "sound/music") {
        sig.has_music = true;
        if let Some(sub) = dir.strip_prefix("sound/music/") {
            match sub.split('/').next().unwrap_or("") {
                "tank" => sig.targets.insert(Tag::InfectedTank),
                "witch" => sig.targets.insert(Tag::InfectedWitch),
                "bacteria" => {
                    if let Some(inf) = match_bacteria_stem(stem) {
                        sig.targets.insert(inf);
                    }
                }
                _ => {}
            }
        }
        return;
    }

    sig.has_audio = true;
    if let Some(sub) = dir.strip_prefix("sound/player/survivor/voice/") {
        if let Some(surv) = match_survivor_name(sub.split('/').next().unwrap_or("")) {
            sig.targets.insert(surv);
        }
        return;
    }
    if dir_is_or_under(dir, "sound/player/survivor/heal") {
        sig.targets.insert(Tag::ItemMedkit);
        return;
    }
    if let Some(sub) = dir
        .strip_prefix("sound/player/items/")
        .or_else(|| dir.strip_prefix("sound/weapons/"))
    {
        let first = sub.split('/').next().unwrap_or("");
        if let Some(target) = match_weapon_or_item_key(first, false) {
            sig.targets.insert(target);
        }
        return;
    }
    if let Some(sub) = dir
        .strip_prefix("sound/player/")
        .or_else(|| dir.strip_prefix("sound/npc/"))
    {
        let first = sub.split('/').next().unwrap_or("");
        if let Some(inf) = match_special_infected_token(first) {
            sig.targets.insert(inf);
        } else if matches!(first, "infected" | "zombie") {
            sig.targets.insert(Tag::InfectedCommon);
        }
    }
}

pub(super) fn inspect_resource(dir: &str, stem: &str, ext: &str, sig: &mut ContentSignals) {
    if matches!(ext, "ttf" | "otf" | "fon") {
        sig.direct_content.insert(Tag::ContentFont);
        return;
    }
    if dir_is_or_under(dir, "resource/ui") || ext == "res" || stem.ends_with("scheme") {
        sig.has_ui_resource = true;
        return;
    }
    if matches!(ext, "txt" | "dat")
        && [
            "closecaption",
            "subtitles_",
            "left4dead2_",
            "l4d2_",
            "l4d360ui_",
            "valve_",
            "gameui_",
            "vgui_",
            "chat_",
            "basemodui_",
        ]
        .iter()
        .any(|p| stem.starts_with(p))
    {
        sig.direct_content.insert(Tag::ContentLocalization);
    }
}

pub(super) fn inspect_materials(dir: &str, stem: &str, ext: &str, sig: &mut ContentSignals) {
    if dir_is_or_under(dir, "materials/correction") {
        if ext == "raw" {
            sig.direct_content.insert(Tag::ContentColorCorrection);
        }
        return;
    }
    if !matches!(ext, "vtf" | "vmt") {
        return;
    }
    if dir_is_or_under(dir, "materials/skybox") {
        sig.direct_content.insert(Tag::ContentSkybox);
        return;
    }
    if dir_is_or_under(dir, "materials/effects") {
        if stem.contains("flashlight") {
            sig.direct_content.insert(Tag::ContentFlashlight);
        } else {
            sig.direct_content.insert(Tag::ContentParticle);
        }
        return;
    }
    if dir_is_or_under(dir, "materials/particle") || dir_is_or_under(dir, "materials/particles") {
        sig.direct_content.insert(Tag::ContentParticle);
        return;
    }
    if dir_is_or_under(dir, "materials/sprites") {
        if stem.contains("crosshair") || stem.starts_with("scope_") {
            sig.has_vgui_general = true;
        } else {
            sig.direct_content.insert(Tag::ContentParticle);
        }
        return;
    }
    if dir_is_or_under(dir, "materials/console") {
        sig.has_vgui_general = true;
        return;
    }
    if dir_is_or_under(dir, "materials/decals") || dir_is_or_under(dir, "materials/vgui/logos") {
        sig.direct_content.insert(Tag::ContentDecal);
        return;
    }
    if dir_is_or_under(dir, "materials/vgui") {
        if dir_is_or_under(dir, "materials/vgui/maps")
            || dir_is_or_under(dir, "materials/vgui/chapters")
            || stem.starts_with("loading_screen_")
            || stem.starts_with("outrotitle_")
            || stem.starts_with("poster_")
        {
            return;
        }
        if stem.starts_with("s_panel_") || stem.starts_with("select_") {
            if let Some(surv) = match_survivor_in_stem(stem) {
                sig.targets.insert(surv);
                sig.has_vgui_companion = true;
                return;
            }
        }
        if dir_is_or_under(dir, "materials/vgui/hud") {
            if let Some(weapon) = match_vgui_weapon_icon(stem) {
                sig.targets.insert(weapon);
                sig.has_vgui_companion = true;
                return;
            }
        }
        sig.has_vgui_general = true;
        return;
    }
    if dir_is_or_under(dir, "materials/models") {
        sig.has_model_material = true;
        if dir_is_or_under(dir, "materials/models/survivors") {
            let matched = dir
                .strip_prefix("materials/models/survivors/")
                .and_then(|sub| match_survivor_in_stem(sub.split('/').next().unwrap_or("")))
                .or_else(|| match_survivor_in_stem(stem));
            if let Some(surv) = matched {
                sig.targets.insert(surv);
            }
            return;
        }
        if dir_is_or_under(dir, "materials/models/weapons/arms") {
            let matched = dir
                .strip_prefix("materials/models/weapons/arms/")
                .and_then(|sub| sub.split('/').find_map(match_survivor_in_stem))
                .or_else(|| match_survivor_in_stem(stem));
            if let Some(surv) = matched {
                sig.targets.insert(surv);
            }
            return;
        }
        if dir_is_or_under(dir, "materials/models/infected") {
            if let Some(sub) = dir.strip_prefix("materials/models/infected/") {
                let first = sub.split('/').next().unwrap_or("");
                if let Some(inf) = match_infected_stem(first) {
                    sig.targets.insert(inf);
                    return;
                } else if matches!(first, "common" | "limbs" | "gibs") {
                    sig.targets.insert(Tag::InfectedCommon);
                    return;
                }
            }
            if let Some(inf) = match_infected_stem(stem) {
                sig.targets.insert(inf);
            }
            return;
        }
        if dir_is_or_under(dir, "materials/models/props_junk") {
            if stem.starts_with("gascan") {
                sig.targets.insert(Tag::ItemGascan);
            } else if exact_or_prefix(stem, "gnome") {
                sig.targets.insert(Tag::ItemGnome);
            }
            return;
        }
        if dir_is_or_under(dir, "materials/models/props/terror") {
            if stem.contains("incendiary_ammo") || stem.contains("explosive_ammo") {
                sig.targets.insert(Tag::ItemAmmoUpgrade);
            }
            return;
        }
        if let Some(rest) = strip_dir_prefix(dir, "materials/models/v_models/weapons")
            .or_else(|| strip_dir_prefix(dir, "materials/models/w_models/weapons"))
            .or_else(|| strip_dir_prefix(dir, "materials/models/weapons"))
        {
            if let Some(target) = match_weapon_material_path(rest, stem) {
                sig.targets.insert(target);
            }
        }
        return;
    }

    sig.has_world_texture = true;
}
