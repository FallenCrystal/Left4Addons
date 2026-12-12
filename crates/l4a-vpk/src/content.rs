use crate::dummy::is_dummy_archive;
use crate::reader::{parse_vpk, VpkReadError};
use std::collections::HashSet;
use std::path::Path;

/// Canonical ordering of detected content tags so tag lists are deterministic and easy to scan:
/// 1. Survivors (L4D2 then L4D1)
/// 2. Special & Common Infected
/// 3. Weapons (Shotguns -> SMGs -> Rifles -> Snipers -> Heavy -> Pistols -> Melees)
/// 4. Items (Medical -> Throwables -> Upgrades -> Carryables)
/// 5. Content / Asset types (Campaign/Map -> Model/Sound/Music/Texture/Anim -> VScript/Mutation/Script -> UI/Effects/etc.)
const CANONICAL_TAG_ORDER: &[&str] = &[
    // L4D2 Survivors
    "survivor:nick",
    "survivor:rochelle",
    "survivor:coach",
    "survivor:ellis",
    // L4D1 Survivors
    "survivor:bill",
    "survivor:zoey",
    "survivor:louis",
    "survivor:francis",
    // Infected
    "infected:tank",
    "infected:witch",
    "infected:hunter",
    "infected:smoker",
    "infected:boomer",
    "infected:charger",
    "infected:jockey",
    "infected:spitter",
    "infected:common",
    // Shotguns
    "weapon:pump_shotgun",
    "weapon:chrome_shotgun",
    "weapon:auto_shotgun",
    "weapon:combat_shotgun",
    // SMGs
    "weapon:smg",
    "weapon:smg_silenced",
    "weapon:smg_mp5",
    // Rifles
    "weapon:rifle_m16",
    "weapon:rifle_ak47",
    "weapon:rifle_desert",
    "weapon:rifle_sg552",
    "weapon:rifle_m60",
    // Snipers
    "weapon:hunting_rifle",
    "weapon:sniper_military",
    "weapon:sniper_scout",
    "weapon:sniper_awp",
    // Heavy / Special
    "weapon:grenade_launcher",
    "weapon:chainsaw",
    // Pistols
    "weapon:pistol",
    "weapon:pistol_magnum",
    // Melees
    "weapon:melee_fireaxe",
    "weapon:melee_katana",
    "weapon:melee_machete",
    "weapon:melee_crowbar",
    "weapon:melee_bat",
    "weapon:melee_cricket_bat",
    "weapon:melee_frying_pan",
    "weapon:melee_guitar",
    "weapon:melee_tonfa",
    "weapon:melee_golfclub",
    "weapon:melee_knife",
    "weapon:melee_pitchfork",
    "weapon:melee_shovel",
    "weapon:melee_riotshield",
    // Items
    "item:medkit",
    "item:defibrillator",
    "item:pain_pills",
    "item:adrenaline",
    "item:molotov",
    "item:pipe_bomb",
    "item:bile_jar",
    "item:ammo_upgrade",
    "item:gascan",
    "item:gnome",
    "item:cola",
    // Content types
    "content:campaign",
    "content:map",
    "content:model",
    "content:sound",
    "content:music",
    "content:texture",
    "content:animation",
    "content:vscript",
    "content:mutation",
    "content:script",
    "content:ui",
    "content:particle",
    "content:skybox",
    "content:color_correction",
    "content:flashlight",
    "content:video",
    "content:font",
    "content:localization",
    "content:decal",
    "content:prop",
];

#[derive(Default)]
struct ContentSignals {
    targets: HashSet<&'static str>,
    bsp_count: usize,
    has_mode: bool,
    has_vscript: bool,
    has_regular_script: bool,
    has_soundscript: bool,
    has_character_or_entity_model: bool,
    has_prop_model: bool,
    has_other_model: bool,
    has_animation: bool,
    has_audio: bool,
    has_music: bool,
    has_model_material: bool,
    has_world_texture: bool,
    has_ui_resource: bool,
    has_vgui_general: bool,
    has_vgui_companion: bool,
    has_particle: bool,
    has_skybox: bool,
    has_color_correction: bool,
    has_flashlight: bool,
    has_video: bool,
    has_font: bool,
    has_localization: bool,
    has_decal: bool,
}

fn normalize_vpk_path_into(raw: &str, out: &mut String) {
    out.clear();
    let trimmed = raw.trim();
    let mut prev_slash = false;
    for ch in trimmed.chars() {
        let c = if ch == '\\' { '/' } else { ch };
        if c == '/' {
            if !out.is_empty() && !prev_slash {
                out.push('/');
                prev_slash = true;
            }
        } else {
            out.push(c.to_ascii_lowercase());
            prev_slash = false;
        }
    }
    // Strip any leading `./` segments after collapsing slashes.
    let mut start = 0;
    while out[start..].starts_with("./") {
        start += 2;
    }
    if start > 0 {
        out.drain(..start);
    }
}

fn dir_is_or_under(dir: &str, prefix: &str) -> bool {
    dir == prefix || (dir.starts_with(prefix) && dir.as_bytes().get(prefix.len()) == Some(&b'/'))
}

fn split_path_parts(norm: &str) -> (&str, &str, &str, &str) {
    let (dir, file) = match norm.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("", norm),
    };
    let (raw_stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) => (s, e),
        None => (file, ""),
    };
    // Strip multi-dot Source Engine mesh suffixes such as `.dx90.vtx`, `.dx80.vtx`, `.sw.vtx`.
    let base_stem = if ext == "vtx" {
        raw_stem
            .strip_suffix(".dx90")
            .or_else(|| raw_stem.strip_suffix(".dx80"))
            .or_else(|| raw_stem.strip_suffix(".sw"))
            .unwrap_or(raw_stem)
    } else {
        raw_stem
    };
    (dir, file, base_stem, ext)
}

fn is_model_ext(ext: &str) -> bool {
    matches!(ext, "mdl" | "vvd" | "vtx" | "phy")
}

fn is_audio_ext(ext: &str) -> bool {
    matches!(ext, "wav" | "mp3" | "ogg")
}

fn is_material_ext(ext: &str) -> bool {
    matches!(ext, "vtf" | "vmt")
}

fn is_font_ext(ext: &str) -> bool {
    matches!(ext, "ttf" | "otf" | "fon")
}

fn is_video_ext(ext: &str) -> bool {
    matches!(ext, "bik" | "webm")
}

fn exact_or_prefix(stem: &str, pat: &str) -> bool {
    stem == pat
        || stem
            .strip_prefix(pat)
            .is_some_and(|rest| rest.starts_with('_') || rest.starts_with('-'))
}

fn contains_token(haystack: &str, token: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == token)
}

fn match_survivor_name(token: &str) -> Option<&'static str> {
    match token {
        "gambler" | "nick" => Some("survivor:nick"),
        "producer" | "rochelle" => Some("survivor:rochelle"),
        "coach" => Some("survivor:coach"),
        "mechanic" | "ellis" => Some("survivor:ellis"),
        "namvet" | "bill" => Some("survivor:bill"),
        "teenangst" | "teengirl" | "zoey" => Some("survivor:zoey"),
        "manager" | "louis" => Some("survivor:louis"),
        "biker" | "francis" => Some("survivor:francis"),
        _ => None,
    }
}

fn match_survivor_in_stem(stem: &str) -> Option<&'static str> {
    for part in stem.split(|c: char| !c.is_ascii_alphanumeric()) {
        if let Some(tag) = match_survivor_name(part) {
            return Some(tag);
        }
    }
    None
}

fn match_special_infected_token(token: &str) -> Option<&'static str> {
    match token {
        "hulk" | "tank" => Some("infected:tank"),
        "witch" => Some("infected:witch"),
        "hunter" => Some("infected:hunter"),
        "smoker" => Some("infected:smoker"),
        "boomer" | "boomette" => Some("infected:boomer"),
        "charger" => Some("infected:charger"),
        "jockey" => Some("infected:jockey"),
        "spitter" => Some("infected:spitter"),
        _ => None,
    }
}

fn match_infected_stem(stem: &str) -> Option<&'static str> {
    if exact_or_prefix(stem, "common") || stem.starts_with("common_") {
        return Some("infected:common");
    }
    if stem.contains("boomer") || stem.contains("boomette") {
        return Some("infected:boomer");
    }
    if exact_or_prefix(stem, "hulk") || exact_or_prefix(stem, "tank") || stem.contains("claw_hulk")
    {
        return Some("infected:tank");
    }
    if exact_or_prefix(stem, "witch") || stem.contains("witch_bride") {
        return Some("infected:witch");
    }
    if exact_or_prefix(stem, "hunter") || stem.contains("claw_hunter") {
        return Some("infected:hunter");
    }
    if exact_or_prefix(stem, "smoker") || stem.contains("claw_smoker") {
        return Some("infected:smoker");
    }
    if exact_or_prefix(stem, "charger") || stem.contains("claw_charger") {
        return Some("infected:charger");
    }
    if exact_or_prefix(stem, "jockey") || stem.contains("claw_jockey") {
        return Some("infected:jockey");
    }
    if exact_or_prefix(stem, "spitter") || stem.contains("claw_spitter") {
        return Some("infected:spitter");
    }
    for part in stem.split(|c: char| !c.is_ascii_alphanumeric()) {
        if let Some(tag) = match_special_infected_token(part) {
            return Some(tag);
        }
    }
    None
}

fn match_bacteria_stem(stem: &str) -> Option<&'static str> {
    if let Some((prefix, _)) = stem.split_once("bacteria") {
        let cleaned = prefix.trim_end_matches(['_', '-']);
        if let Some(inf) = match_special_infected_token(cleaned) {
            return Some(inf);
        }
        if let Some(inf) = match_infected_stem(cleaned) {
            return Some(inf);
        }
    }
    match_infected_stem(stem)
}

fn match_weapon_or_item_model(dir: &str, stem: &str) -> Option<&'static str> {
    // Shotguns (check specific variants before generic pump/w_shotgun)
    if exact_or_prefix(stem, "v_shotgun_chrome")
        || exact_or_prefix(stem, "w_pumpshotgun_a")
        || exact_or_prefix(stem, "w_shotgun_chrome")
    {
        return Some("weapon:chrome_shotgun");
    }
    if exact_or_prefix(stem, "v_shotgun_spas") || exact_or_prefix(stem, "w_shotgun_spas") {
        return Some("weapon:combat_shotgun");
    }
    if exact_or_prefix(stem, "v_autoshotgun")
        || exact_or_prefix(stem, "w_autoshot_m4super")
        || exact_or_prefix(stem, "w_autoshotgun")
    {
        return Some("weapon:auto_shotgun");
    }
    if exact_or_prefix(stem, "v_pumpshotgun") || stem == "w_shotgun" || stem == "w_pumpshotgun" {
        return Some("weapon:pump_shotgun");
    }

    // SMGs (check silenced & MP5 before generic v_smg)
    if exact_or_prefix(stem, "v_silenced_smg")
        || exact_or_prefix(stem, "w_smg_silenced")
        || stem == "v_smg_a"
        || stem == "w_smg_a"
    {
        return Some("weapon:smg_silenced");
    }
    if exact_or_prefix(stem, "v_smg_mp5")
        || exact_or_prefix(stem, "w_smg_mp5")
        || exact_or_prefix(stem, "v_rif_mp5")
    {
        return Some("weapon:smg_mp5");
    }
    if stem == "v_smg" || exact_or_prefix(stem, "v_smg_uzi") || exact_or_prefix(stem, "w_smg_uzi") {
        return Some("weapon:smg");
    }

    // Rifles (check AK-47, Desert/SCAR, SG552, M60 before generic v_rifle)
    if exact_or_prefix(stem, "v_rifle_ak47") || exact_or_prefix(stem, "w_rifle_ak47") {
        return Some("weapon:rifle_ak47");
    }
    if exact_or_prefix(stem, "v_desert_rifle") || exact_or_prefix(stem, "w_desert_rifle") {
        return Some("weapon:rifle_desert");
    }
    if exact_or_prefix(stem, "v_rifle_sg552")
        || exact_or_prefix(stem, "w_rifle_sg552")
        || exact_or_prefix(stem, "v_rif_sg552")
    {
        return Some("weapon:rifle_sg552");
    }
    if exact_or_prefix(stem, "v_m60")
        || exact_or_prefix(stem, "w_m60")
        || exact_or_prefix(stem, "v_rifle_m60")
        || exact_or_prefix(stem, "w_rifle_m60")
    {
        return Some("weapon:rifle_m60");
    }
    if stem == "v_rifle"
        || exact_or_prefix(stem, "v_rifle_m16")
        || exact_or_prefix(stem, "w_rifle_m16a2")
        || stem == "w_rifle_b"
    {
        return Some("weapon:rifle_m16");
    }

    // Snipers
    if exact_or_prefix(stem, "v_huntingrifle")
        || exact_or_prefix(stem, "w_sniper_mini14")
        || exact_or_prefix(stem, "w_huntingrifle")
    {
        return Some("weapon:hunting_rifle");
    }
    if exact_or_prefix(stem, "v_sniper_military") || exact_or_prefix(stem, "w_sniper_military") {
        return Some("weapon:sniper_military");
    }
    if exact_or_prefix(stem, "v_snip_scout")
        || exact_or_prefix(stem, "v_sniper_scout")
        || exact_or_prefix(stem, "w_sniper_scout")
    {
        return Some("weapon:sniper_scout");
    }
    if exact_or_prefix(stem, "v_snip_awp")
        || exact_or_prefix(stem, "v_sniper_awp")
        || exact_or_prefix(stem, "w_sniper_awp")
    {
        return Some("weapon:sniper_awp");
    }

    // Heavy / Special
    if exact_or_prefix(stem, "v_grenade_launcher")
        || exact_or_prefix(stem, "w_grenade_launcher")
        || exact_or_prefix(stem, "w_he_grenade")
    {
        return Some("weapon:grenade_launcher");
    }
    if exact_or_prefix(stem, "v_chainsaw") || exact_or_prefix(stem, "w_chainsaw") {
        return Some("weapon:chainsaw");
    }

    // Pistols
    if exact_or_prefix(stem, "v_desert_eagle") || exact_or_prefix(stem, "w_desert_eagle") {
        return Some("weapon:pistol_magnum");
    }
    if stem == "v_pistol"
        || stem == "v_pistola"
        || stem == "v_pistol_a"
        || stem == "v_pistol_b"
        || stem.starts_with("v_dual_pistol")
        || exact_or_prefix(stem, "w_pistol_a")
        || exact_or_prefix(stem, "w_pistol_b")
    {
        return Some("weapon:pistol");
    }

    // Melees
    if exact_or_prefix(stem, "v_fireaxe")
        || exact_or_prefix(stem, "w_fireaxe")
        || exact_or_prefix(stem, "w_melee_fireaxe")
    {
        return Some("weapon:melee_fireaxe");
    }
    if exact_or_prefix(stem, "v_katana")
        || exact_or_prefix(stem, "w_katana")
        || exact_or_prefix(stem, "w_melee_katana")
    {
        return Some("weapon:melee_katana");
    }
    if exact_or_prefix(stem, "v_machete")
        || exact_or_prefix(stem, "w_machete")
        || exact_or_prefix(stem, "w_melee_machete")
    {
        return Some("weapon:melee_machete");
    }
    if exact_or_prefix(stem, "v_crowbar")
        || exact_or_prefix(stem, "w_crowbar")
        || exact_or_prefix(stem, "w_melee_crowbar")
    {
        return Some("weapon:melee_crowbar");
    }
    if exact_or_prefix(stem, "v_cricket_bat")
        || exact_or_prefix(stem, "w_cricket_bat")
        || exact_or_prefix(stem, "w_melee_cricket_bat")
    {
        return Some("weapon:melee_cricket_bat");
    }
    if stem == "v_bat"
        || stem == "w_bat"
        || exact_or_prefix(stem, "w_melee_bat")
        || exact_or_prefix(stem, "v_baseball_bat")
        || exact_or_prefix(stem, "w_baseball_bat")
    {
        return Some("weapon:melee_bat");
    }
    if exact_or_prefix(stem, "v_frying_pan")
        || exact_or_prefix(stem, "w_frying_pan")
        || exact_or_prefix(stem, "w_melee_frying_pan")
    {
        return Some("weapon:melee_frying_pan");
    }
    if exact_or_prefix(stem, "v_electric_guitar")
        || exact_or_prefix(stem, "w_electric_guitar")
        || exact_or_prefix(stem, "w_melee_electric_guitar")
    {
        return Some("weapon:melee_guitar");
    }
    if exact_or_prefix(stem, "v_tonfa")
        || exact_or_prefix(stem, "w_tonfa")
        || exact_or_prefix(stem, "w_melee_tonfa")
    {
        return Some("weapon:melee_tonfa");
    }
    if exact_or_prefix(stem, "v_golfclub")
        || exact_or_prefix(stem, "w_golfclub")
        || exact_or_prefix(stem, "w_melee_golfclub")
    {
        return Some("weapon:melee_golfclub");
    }
    if exact_or_prefix(stem, "v_knife_t")
        || exact_or_prefix(stem, "w_knife_t")
        || stem == "v_knife"
        || stem == "w_knife"
    {
        return Some("weapon:melee_knife");
    }
    if exact_or_prefix(stem, "v_pitchfork")
        || exact_or_prefix(stem, "w_pitchfork")
        || exact_or_prefix(stem, "w_melee_pitchfork")
    {
        return Some("weapon:melee_pitchfork");
    }
    if exact_or_prefix(stem, "v_shovel")
        || exact_or_prefix(stem, "w_shovel")
        || exact_or_prefix(stem, "w_melee_shovel")
    {
        return Some("weapon:melee_shovel");
    }
    if exact_or_prefix(stem, "v_riotshield")
        || exact_or_prefix(stem, "w_riotshield")
        || exact_or_prefix(stem, "w_melee_riotshield")
    {
        return Some("weapon:melee_riotshield");
    }

    // Medical & Throwables & Upgrades
    if exact_or_prefix(stem, "v_medkit")
        || exact_or_prefix(stem, "v_eq_medkit")
        || exact_or_prefix(stem, "w_eq_medkit")
    {
        return Some("item:medkit");
    }
    if exact_or_prefix(stem, "v_defibrillator")
        || exact_or_prefix(stem, "v_eq_defibrillator")
        || exact_or_prefix(stem, "w_eq_defibrillator")
        || exact_or_prefix(stem, "v_defib")
    {
        return Some("item:defibrillator");
    }
    if exact_or_prefix(stem, "v_painpills")
        || exact_or_prefix(stem, "v_eq_painpills")
        || exact_or_prefix(stem, "w_eq_painpills")
    {
        return Some("item:pain_pills");
    }
    if exact_or_prefix(stem, "v_adrenaline")
        || exact_or_prefix(stem, "v_eq_adrenaline")
        || exact_or_prefix(stem, "w_eq_adrenaline")
    {
        return Some("item:adrenaline");
    }
    if exact_or_prefix(stem, "v_molotov")
        || exact_or_prefix(stem, "v_eq_molotov")
        || exact_or_prefix(stem, "w_eq_molotov")
    {
        return Some("item:molotov");
    }
    if exact_or_prefix(stem, "v_pipebomb")
        || exact_or_prefix(stem, "v_eq_pipebomb")
        || exact_or_prefix(stem, "w_eq_pipebomb")
    {
        return Some("item:pipe_bomb");
    }
    if exact_or_prefix(stem, "v_bile_flask")
        || exact_or_prefix(stem, "v_eq_bile_flask")
        || exact_or_prefix(stem, "w_eq_bile_flask")
    {
        return Some("item:bile_jar");
    }
    if exact_or_prefix(stem, "v_incendiary_ammopack")
        || exact_or_prefix(stem, "w_eq_incendiary_ammopack")
        || exact_or_prefix(stem, "v_explosive_ammopack")
        || exact_or_prefix(stem, "w_eq_explosive_ammopack")
    {
        return Some("item:ammo_upgrade");
    }
    if exact_or_prefix(stem, "w_cola") || exact_or_prefix(stem, "v_cola") {
        return Some("item:cola");
    }
    if exact_or_prefix(stem, "v_gascan") || exact_or_prefix(stem, "w_gascan") {
        return Some("item:gascan");
    }
    if exact_or_prefix(stem, "v_gnome") || exact_or_prefix(stem, "w_gnome") {
        return Some("item:gnome");
    }

    // Deployed upgrade ammo packs under models/props/terror/
    if dir_is_or_under(dir, "models/props/terror")
        && (exact_or_prefix(stem, "incendiary_ammo") || exact_or_prefix(stem, "explosive_ammo"))
    {
        return Some("item:ammo_upgrade");
    }

    // Carryable props under models/props_junk/
    if dir_is_or_under(dir, "models/props_junk") {
        if stem.starts_with("gascan") {
            return Some("item:gascan");
        }
        if stem == "gnome" || stem.starts_with("gnome_") {
            return Some("item:gnome");
        }
    }

    None
}

fn match_weapon_script(dir: &str, stem: &str) -> Option<&'static str> {
    if dir == "scripts/melee" {
        return match stem {
            "fireaxe" => Some("weapon:melee_fireaxe"),
            "katana" => Some("weapon:melee_katana"),
            "machete" => Some("weapon:melee_machete"),
            "crowbar" => Some("weapon:melee_crowbar"),
            "baseball_bat" => Some("weapon:melee_bat"),
            "cricket_bat" => Some("weapon:melee_cricket_bat"),
            "frying_pan" => Some("weapon:melee_frying_pan"),
            "electric_guitar" => Some("weapon:melee_guitar"),
            "tonfa" => Some("weapon:melee_tonfa"),
            "golfclub" => Some("weapon:melee_golfclub"),
            "knife" => Some("weapon:melee_knife"),
            "pitchfork" => Some("weapon:melee_pitchfork"),
            "shovel" => Some("weapon:melee_shovel"),
            "riotshield" => Some("weapon:melee_riotshield"),
            _ => None,
        };
    }
    if dir == "scripts" {
        return match stem {
            "weapon_pumpshotgun" => Some("weapon:pump_shotgun"),
            "weapon_shotgun_chrome" => Some("weapon:chrome_shotgun"),
            "weapon_autoshotgun" => Some("weapon:auto_shotgun"),
            "weapon_shotgun_spas" => Some("weapon:combat_shotgun"),
            "weapon_smg" => Some("weapon:smg"),
            "weapon_smg_silenced" => Some("weapon:smg_silenced"),
            "weapon_smg_mp5" => Some("weapon:smg_mp5"),
            "weapon_rifle" => Some("weapon:rifle_m16"),
            "weapon_rifle_ak47" => Some("weapon:rifle_ak47"),
            "weapon_rifle_desert" => Some("weapon:rifle_desert"),
            "weapon_rifle_sg552" => Some("weapon:rifle_sg552"),
            "weapon_rifle_m60" => Some("weapon:rifle_m60"),
            "weapon_hunting_rifle" => Some("weapon:hunting_rifle"),
            "weapon_sniper_military" => Some("weapon:sniper_military"),
            "weapon_sniper_scout" => Some("weapon:sniper_scout"),
            "weapon_sniper_awp" => Some("weapon:sniper_awp"),
            "weapon_grenade_launcher" => Some("weapon:grenade_launcher"),
            "weapon_chainsaw" => Some("weapon:chainsaw"),
            "weapon_pistol" => Some("weapon:pistol"),
            "weapon_pistol_magnum" => Some("weapon:pistol_magnum"),
            "weapon_first_aid_kit" => Some("item:medkit"),
            "weapon_defibrillator" => Some("item:defibrillator"),
            "weapon_pain_pills" => Some("item:pain_pills"),
            "weapon_adrenaline" => Some("item:adrenaline"),
            "weapon_molotov" => Some("item:molotov"),
            "weapon_pipe_bomb" => Some("item:pipe_bomb"),
            "weapon_vomitjar" => Some("item:bile_jar"),
            "weapon_upgradepack_incendiary" | "weapon_upgradepack_explosive" => {
                Some("item:ammo_upgrade")
            }
            "weapon_gascan" => Some("item:gascan"),
            "weapon_gnome" => Some("item:gnome"),
            "weapon_cola_bottles" => Some("item:cola"),
            _ => None,
        };
    }
    None
}

fn match_weapon_sound_subdir(subdir: &str) -> Option<&'static str> {
    match subdir {
        "shotgun" | "pumpshotgun" => Some("weapon:pump_shotgun"),
        "shotgun_chrome" => Some("weapon:chrome_shotgun"),
        "auto_shotgun" => Some("weapon:auto_shotgun"),
        "auto_shotgun_spas" | "shotgun_spas" => Some("weapon:combat_shotgun"),
        "smg" => Some("weapon:smg"),
        "smg_silenced" => Some("weapon:smg_silenced"),
        "mp5navy" | "smg_mp5" => Some("weapon:smg_mp5"),
        "rifle" => Some("weapon:rifle_m16"),
        "rifle_ak47" | "ak47" => Some("weapon:rifle_ak47"),
        "rifle_desert" | "desert_rifle" => Some("weapon:rifle_desert"),
        "sg552" | "rifle_sg552" => Some("weapon:rifle_sg552"),
        "machinegun_m60" | "m60" => Some("weapon:rifle_m60"),
        "hunting_rifle" => Some("weapon:hunting_rifle"),
        "sniper_military" => Some("weapon:sniper_military"),
        "scout" | "sniper_scout" => Some("weapon:sniper_scout"),
        "awp" | "sniper_awp" => Some("weapon:sniper_awp"),
        "grenade_launcher" => Some("weapon:grenade_launcher"),
        "chainsaw" => Some("weapon:chainsaw"),
        "pistol" => Some("weapon:pistol"),
        "magnum" | "deagle" => Some("weapon:pistol_magnum"),
        "axe" | "fireaxe" => Some("weapon:melee_fireaxe"),
        "katana" => Some("weapon:melee_katana"),
        "machete" => Some("weapon:melee_machete"),
        "crowbar" => Some("weapon:melee_crowbar"),
        "bat" | "baseball_bat" => Some("weapon:melee_bat"),
        "cricket_bat" => Some("weapon:melee_cricket_bat"),
        "pan" | "frying_pan" => Some("weapon:melee_frying_pan"),
        "guitar" | "electric_guitar" => Some("weapon:melee_guitar"),
        "tonfa" | "nightstick" => Some("weapon:melee_tonfa"),
        "golf_club" | "golfclub" => Some("weapon:melee_golfclub"),
        "knife" => Some("weapon:melee_knife"),
        "pitchfork" => Some("weapon:melee_pitchfork"),
        "shovel" => Some("weapon:melee_shovel"),
        "riotshield" => Some("weapon:melee_riotshield"),
        "medkit" | "first_aid_kit" => Some("item:medkit"),
        "defibrillator" | "defib" => Some("item:defibrillator"),
        "pain_pills" | "painpills" => Some("item:pain_pills"),
        "adrenaline" => Some("item:adrenaline"),
        "molotov" => Some("item:molotov"),
        "hegrenade" | "pipe_bomb" | "pipebomb" => Some("item:pipe_bomb"),
        "bile_jar" | "vomitjar" => Some("item:bile_jar"),
        _ => None,
    }
}

fn match_melee_token(text: &str) -> Option<&'static str> {
    if text.contains("fireaxe") || contains_token(text, "axe") {
        Some("weapon:melee_fireaxe")
    } else if text.contains("katana") {
        Some("weapon:melee_katana")
    } else if text.contains("machete") {
        Some("weapon:melee_machete")
    } else if text.contains("crowbar") {
        Some("weapon:melee_crowbar")
    } else if text.contains("cricket") {
        Some("weapon:melee_cricket_bat")
    } else if text.contains("baseball") || contains_token(text, "bat") {
        Some("weapon:melee_bat")
    } else if text.contains("frying_pan") || contains_token(text, "pan") {
        Some("weapon:melee_frying_pan")
    } else if text.contains("guitar") {
        Some("weapon:melee_guitar")
    } else if text.contains("tonfa") || text.contains("nightstick") {
        Some("weapon:melee_tonfa")
    } else if text.contains("golf") {
        Some("weapon:melee_golfclub")
    } else if text.contains("knife") {
        Some("weapon:melee_knife")
    } else if text.contains("pitchfork") {
        Some("weapon:melee_pitchfork")
    } else if text.contains("shovel") {
        Some("weapon:melee_shovel")
    } else if text.contains("riotshield") || text.contains("shield") {
        Some("weapon:melee_riotshield")
    } else {
        None
    }
}

fn match_weapon_material_path(rest_after_weapons: &str, stem: &str) -> Option<&'static str> {
    let trimmed = rest_after_weapons
        .strip_prefix("v_models/")
        .or_else(|| rest_after_weapons.strip_prefix("w_models/"))
        .unwrap_or(rest_after_weapons);
    let mut parts = trimmed.split('/');
    let raw_subdir = parts.next().unwrap_or("");
    let subdir = raw_subdir
        .strip_prefix("w_")
        .or_else(|| raw_subdir.strip_prefix("v_"))
        .unwrap_or(raw_subdir);

    match subdir {
        "shotgun" => {
            if stem.contains("chrome") {
                Some("weapon:chrome_shotgun")
            } else if stem.contains("spas") {
                Some("weapon:combat_shotgun")
            } else if stem.contains("autoshot") || stem.contains("m4super") {
                Some("weapon:auto_shotgun")
            } else if stem.contains("shotgun") || stem.contains("pump") {
                Some("weapon:pump_shotgun")
            } else {
                None
            }
        }
        "pumpshotgun" => Some("weapon:pump_shotgun"),
        "shotgun_chrome" | "pumpshotgun_a" => Some("weapon:chrome_shotgun"),
        "auto_shotgun" | "autoshotgun" | "autoshot_m4super" => Some("weapon:auto_shotgun"),
        "shotgun_spas" | "auto_shotgun_spas" => Some("weapon:combat_shotgun"),
        "smg" => {
            if stem.contains("silenced") || stem == "smg_a" || stem.starts_with("smg_a_") {
                Some("weapon:smg_silenced")
            } else if stem.contains("mp5") {
                Some("weapon:smg_mp5")
            } else if stem.contains("smg") || stem.contains("uzi") {
                Some("weapon:smg")
            } else {
                None
            }
        }
        "smg_uzi" => Some("weapon:smg"),
        "smg_silenced" | "smg_a" => Some("weapon:smg_silenced"),
        "smg_mp5" | "mp5" | "rif_mp5" => Some("weapon:smg_mp5"),
        "rifle" => {
            if stem.contains("ak47") {
                Some("weapon:rifle_ak47")
            } else if stem.contains("desert") || stem.contains("scar") {
                Some("weapon:rifle_desert")
            } else if stem.contains("sg552") {
                Some("weapon:rifle_sg552")
            } else if stem.contains("m60") {
                Some("weapon:rifle_m60")
            } else if stem.contains("m16") || stem == "rifle" || stem.starts_with("rifle_") {
                Some("weapon:rifle_m16")
            } else {
                None
            }
        }
        "rifle_m16" | "rifle_m16a2" | "rifle_b" => Some("weapon:rifle_m16"),
        "ak47" | "rifle_ak47" => Some("weapon:rifle_ak47"),
        "desert_rifle" | "rifle_desert" => Some("weapon:rifle_desert"),
        "sg552" | "rifle_sg552" | "rif_sg552" => Some("weapon:rifle_sg552"),
        "m60" | "rifle_m60" => Some("weapon:rifle_m60"),
        "sniper" => {
            if stem.contains("military") {
                Some("weapon:sniper_military")
            } else if stem.contains("scout") {
                Some("weapon:sniper_scout")
            } else if stem.contains("awp") {
                Some("weapon:sniper_awp")
            } else if stem.contains("hunting") || stem.contains("mini14") {
                Some("weapon:hunting_rifle")
            } else {
                None
            }
        }
        "hunting_rifle" | "huntingrifle" | "sniper_mini14" => Some("weapon:hunting_rifle"),
        "sniper_military" => Some("weapon:sniper_military"),
        "sniper_scout" | "snip_scout" | "scout" => Some("weapon:sniper_scout"),
        "sniper_awp" | "snip_awp" | "awp" => Some("weapon:sniper_awp"),
        "grenade_launcher" => Some("weapon:grenade_launcher"),
        "chainsaw" => Some("weapon:chainsaw"),
        "pistol" => {
            if stem.contains("deagle") || stem.contains("desert_eagle") || stem.contains("magnum") {
                Some("weapon:pistol_magnum")
            } else if stem.contains("pistol") || stem.contains("p220") {
                Some("weapon:pistol")
            } else {
                None
            }
        }
        "pistol_a" | "pistol_b" => Some("weapon:pistol"),
        "desert_eagle" | "magnum" => Some("weapon:pistol_magnum"),
        "knife_t" | "knife" => Some("weapon:melee_knife"),
        "melee" => {
            for seg in parts {
                if let Some(tag) = match_melee_token(seg) {
                    return Some(tag);
                }
            }
            match_melee_token(stem)
        }
        "eq_medkit" | "medkit" => Some("item:medkit"),
        "eq_defibrillator" | "defibrillator" => Some("item:defibrillator"),
        "eq_painpills" | "painpills" => Some("item:pain_pills"),
        "eq_adrenaline" | "adrenaline" => Some("item:adrenaline"),
        "eq_molotov" | "molotov" => Some("item:molotov"),
        "eq_pipebomb" | "pipebomb" => Some("item:pipe_bomb"),
        "eq_bile_flask" | "bile_flask" | "vomitjar" => Some("item:bile_jar"),
        "eq_ammopack"
        | "ammopack"
        | "incendiary_ammopack"
        | "explosive_ammopack"
        | "eq_incendiary_ammopack"
        | "eq_explosive_ammopack" => Some("item:ammo_upgrade"),
        "cola" => Some("item:cola"),
        _ => None,
    }
}

fn match_vgui_weapon_icon(stem: &str) -> Option<&'static str> {
    let cleaned = stem
        .strip_prefix("icon_melee_")
        .or_else(|| stem.strip_prefix("icon_weapon_"))
        .or_else(|| stem.strip_prefix("icon_"))
        .or_else(|| stem.strip_prefix("weapon_"))
        .or_else(|| stem.strip_prefix("melee_"))
        .unwrap_or(stem);
    match cleaned {
        "pumpshotgun" | "shotgun" => Some("weapon:pump_shotgun"),
        "shotgun_chrome" => Some("weapon:chrome_shotgun"),
        "autoshotgun" | "auto_shotgun" => Some("weapon:auto_shotgun"),
        "shotgun_spas" => Some("weapon:combat_shotgun"),
        "smg" => Some("weapon:smg"),
        "smg_silenced" => Some("weapon:smg_silenced"),
        "smg_mp5" => Some("weapon:smg_mp5"),
        "rifle" | "rifle_m16" => Some("weapon:rifle_m16"),
        "rifle_ak47" => Some("weapon:rifle_ak47"),
        "rifle_desert" => Some("weapon:rifle_desert"),
        "rifle_sg552" => Some("weapon:rifle_sg552"),
        "rifle_m60" => Some("weapon:rifle_m60"),
        "hunting_rifle" => Some("weapon:hunting_rifle"),
        "sniper_military" => Some("weapon:sniper_military"),
        "sniper_scout" => Some("weapon:sniper_scout"),
        "sniper_awp" => Some("weapon:sniper_awp"),
        "grenade_launcher" => Some("weapon:grenade_launcher"),
        "chainsaw" => Some("weapon:chainsaw"),
        "pistol" | "pistol_dual" => Some("weapon:pistol"),
        "pistol_magnum" => Some("weapon:pistol_magnum"),
        "fireaxe" | "axe" => Some("weapon:melee_fireaxe"),
        "katana" => Some("weapon:melee_katana"),
        "machete" => Some("weapon:melee_machete"),
        "crowbar" => Some("weapon:melee_crowbar"),
        "baseball_bat" | "bat" => Some("weapon:melee_bat"),
        "cricket_bat" => Some("weapon:melee_cricket_bat"),
        "frying_pan" | "pan" => Some("weapon:melee_frying_pan"),
        "electric_guitar" | "guitar" => Some("weapon:melee_guitar"),
        "tonfa" | "nightstick" => Some("weapon:melee_tonfa"),
        "golfclub" | "golf_club" => Some("weapon:melee_golfclub"),
        "knife" => Some("weapon:melee_knife"),
        "pitchfork" => Some("weapon:melee_pitchfork"),
        "shovel" => Some("weapon:melee_shovel"),
        "riotshield" => Some("weapon:melee_riotshield"),
        "first_aid_kit" | "medkit" => Some("item:medkit"),
        "defibrillator" => Some("item:defibrillator"),
        "pain_pills" | "painpills" => Some("item:pain_pills"),
        "adrenaline" => Some("item:adrenaline"),
        "molotov" => Some("item:molotov"),
        "pipe_bomb" | "pipebomb" => Some("item:pipe_bomb"),
        "vomitjar" | "bile_flask" => Some("item:bile_jar"),
        "upgradepack_incendiary" | "upgradepack_explosive" => Some("item:ammo_upgrade"),
        _ => None,
    }
}

fn inspect_path(norm: &str, sig: &mut ContentSignals) {
    if norm.is_empty()
        || norm == "addoninfo.txt"
        || norm.starts_with("addonimage.")
        || norm.ends_with("/addoninfo.txt")
    {
        return;
    }

    let (dir, file, stem, ext) = split_path_parts(norm);

    // 1. Missions / Maps / Modes
    if dir_is_or_under(dir, "missions") && ext == "txt" {
        // Mission descriptors may belong to a multi-chapter campaign, a 1-map survival map,
        // or a mission-only localization/patch VPK; do not infer campaign or suppress tags from
        // `missions/*.txt` alone without `.bsp` files.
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
    if dir_is_or_under(dir, "scripts/vscripts") {
        if matches!(ext, "nut" | "nuc") {
            sig.has_vscript = true;
        }
        return;
    }
    if dir_is_or_under(dir, "scripts") {
        if file == "hudlayout.res" || stem.starts_with("hudanimations") {
            sig.has_ui_resource = true;
            return;
        }
        if stem.starts_with("game_sounds") || stem.starts_with("level_sounds") {
            sig.has_soundscript = true;
            return;
        }
        if let Some(target) = match_weapon_script(dir, stem) {
            sig.targets.insert(target);
            sig.has_regular_script = true;
            return;
        }
        if matches!(ext, "txt" | "res" | "cfg") {
            sig.has_regular_script = true;
        }
        return;
    }
    if dir_is_or_under(dir, "cfg") && ext == "cfg" {
        sig.has_regular_script = true;
        return;
    }

    // 3. Models & Animations
    if dir_is_or_under(dir, "models") {
        if ext == "ani" {
            sig.has_animation = true;
            if let Some(surv) = match_survivor_in_stem(stem) {
                sig.targets.insert(surv);
            } else if dir_is_or_under(dir, "models/infected") {
                if let Some(inf) = match_infected_stem(stem) {
                    sig.targets.insert(inf);
                }
            }
            return;
        }
        if !is_model_ext(ext) {
            return;
        }

        // Survivors
        if dir_is_or_under(dir, "models/survivors") {
            if let Some(surv) = match_survivor_in_stem(stem) {
                sig.targets.insert(surv);
            }
            if stem.starts_with("anim_") || stem.starts_with("gestures_") {
                sig.has_animation = true;
            } else {
                sig.has_character_or_entity_model = true;
            }
            return;
        }
        // First-person survivor arms
        if dir_is_or_under(dir, "models/weapons/arms") {
            if let Some(surv) = match_survivor_in_stem(stem) {
                sig.targets.insert(surv);
            }
            sig.has_character_or_entity_model = true;
            return;
        }
        // Infected
        if dir_is_or_under(dir, "models/infected") {
            if let Some(inf) = match_infected_stem(stem) {
                sig.targets.insert(inf);
            } else if dir_is_or_under(dir, "models/infected/limbs")
                || dir_is_or_under(dir, "models/infected/gibs")
            {
                sig.targets.insert("infected:common");
            }
            if stem.starts_with("anim_") {
                sig.has_animation = true;
            } else {
                sig.has_character_or_entity_model = true;
            }
            return;
        }
        // Versus SI claws in v_models/weapons/
        if stem.starts_with("v_claw_") {
            if let Some(inf) = match_infected_stem(stem) {
                sig.targets.insert(inf);
            }
            sig.has_character_or_entity_model = true;
            return;
        }
        // Weapons & items
        if let Some(target) = match_weapon_or_item_model(dir, stem) {
            sig.targets.insert(target);
            sig.has_character_or_entity_model = true;
            return;
        }
        // Props vs generic models
        if dir_is_or_under(dir, "models/props") || dir.starts_with("models/props_") {
            sig.has_prop_model = true;
        } else {
            sig.has_other_model = true;
        }
        return;
    }

    // 4. Scenes & Expressions (Choreography / Animation)
    if dir_is_or_under(dir, "scenes") {
        if ext == "vcd" {
            sig.has_animation = true;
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
        sig.has_animation = true;
        return;
    }

    // 5. Sound & Music
    if dir_is_or_under(dir, "sound") {
        if !is_audio_ext(ext) {
            return;
        }
        if dir_is_or_under(dir, "sound/music") {
            sig.has_music = true;
            if let Some(sub) = dir.strip_prefix("sound/music/") {
                let first = sub.split('/').next().unwrap_or("");
                match first {
                    "tank" => {
                        sig.targets.insert("infected:tank");
                    }
                    "witch" => {
                        sig.targets.insert("infected:witch");
                    }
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
            let first = sub.split('/').next().unwrap_or("");
            if let Some(surv) = match_survivor_name(first) {
                sig.targets.insert(surv);
            }
            return;
        }
        if dir_is_or_under(dir, "sound/player/survivor/heal") {
            sig.targets.insert("item:medkit");
            return;
        }
        if let Some(sub) = dir.strip_prefix("sound/player/items/") {
            let first = sub.split('/').next().unwrap_or("");
            if let Some(target) = match_weapon_sound_subdir(first) {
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
            } else if first == "infected" || first == "zombie" {
                sig.targets.insert("infected:common");
            }
            return;
        }
        if let Some(sub) = dir.strip_prefix("sound/weapons/") {
            let first = sub.split('/').next().unwrap_or("");
            if let Some(target) = match_weapon_sound_subdir(first) {
                sig.targets.insert(target);
            }
        }
        return;
    }

    // 6. Particles
    if dir_is_or_under(dir, "particles") && ext == "pcf" {
        sig.has_particle = true;
        return;
    }

    // 7. Resource (Fonts, UI Layouts/Schemes, Localization/Captions)
    if dir_is_or_under(dir, "resource") {
        if is_font_ext(ext) {
            sig.has_font = true;
            return;
        }
        if dir_is_or_under(dir, "resource/ui") || ext == "res" || stem.ends_with("scheme") {
            sig.has_ui_resource = true;
            return;
        }
        if matches!(ext, "txt" | "dat")
            && (stem.starts_with("closecaption")
                || stem.starts_with("subtitles_")
                || stem.starts_with("left4dead2_")
                || stem.starts_with("l4d2_")
                || stem.starts_with("l4d360ui_")
                || stem.starts_with("valve_")
                || stem.starts_with("gameui_")
                || stem.starts_with("vgui_")
                || stem.starts_with("chat_")
                || stem.starts_with("basemodui_"))
        {
            sig.has_localization = true;
        }
        return;
    }

    // 8. Media (Background Menu Videos)
    if dir_is_or_under(dir, "media") && is_video_ext(ext) {
        sig.has_video = true;
        return;
    }

    // 9. Materials (Textures, Skybox, Color Correction, Flashlight, VGUI, Decals, Particles, Model Skins)
    if dir_is_or_under(dir, "materials") {
        if dir_is_or_under(dir, "materials/correction") {
            if ext == "raw" {
                sig.has_color_correction = true;
            }
            return;
        }
        if !is_material_ext(ext) {
            return;
        }
        if dir_is_or_under(dir, "materials/skybox") {
            sig.has_skybox = true;
            return;
        }
        if dir_is_or_under(dir, "materials/effects") {
            if stem.contains("flashlight") {
                sig.has_flashlight = true;
            } else {
                sig.has_particle = true;
            }
            return;
        }
        if dir_is_or_under(dir, "materials/particle") || dir_is_or_under(dir, "materials/particles")
        {
            sig.has_particle = true;
            return;
        }
        if dir_is_or_under(dir, "materials/sprites") {
            if stem.contains("crosshair") {
                sig.has_vgui_general = true;
            } else {
                sig.has_particle = true;
            }
            return;
        }
        if dir_is_or_under(dir, "materials/decals") || dir_is_or_under(dir, "materials/vgui/logos")
        {
            sig.has_decal = true;
            return;
        }
        if dir_is_or_under(dir, "materials/vgui") {
            if dir_is_or_under(dir, "materials/vgui/maps")
                || dir_is_or_under(dir, "materials/vgui/chapters")
                || stem.starts_with("loading_screen_")
                || stem.starts_with("outrotitle_")
                || stem.starts_with("poster_")
            {
                // Campaign poster / loading screen artwork; do not spam UI tag on maps or asset parts.
                return;
            }
            let is_survivor_portrait = stem.starts_with("s_panel_") || stem.starts_with("select_");
            if is_survivor_portrait {
                if let Some(surv) = match_survivor_in_stem(stem) {
                    sig.targets.insert(surv);
                }
                sig.has_vgui_companion = true;
                return;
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
                if let Some(sub) = dir.strip_prefix("materials/models/survivors/") {
                    let first = sub.split('/').next().unwrap_or("");
                    if let Some(surv) = match_survivor_in_stem(first) {
                        sig.targets.insert(surv);
                        return;
                    }
                }
                if let Some(surv) = match_survivor_in_stem(stem) {
                    sig.targets.insert(surv);
                }
                return;
            }
            if dir_is_or_under(dir, "materials/models/weapons/arms") {
                if let Some(sub) = dir.strip_prefix("materials/models/weapons/arms/") {
                    for seg in sub.split('/') {
                        if let Some(surv) = match_survivor_in_stem(seg) {
                            sig.targets.insert(surv);
                            return;
                        }
                    }
                }
                if let Some(surv) = match_survivor_in_stem(stem) {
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
                        sig.targets.insert("infected:common");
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
                    sig.targets.insert("item:gascan");
                } else if stem == "gnome" || stem.starts_with("gnome_") {
                    sig.targets.insert("item:gnome");
                }
                return;
            }
            if dir_is_or_under(dir, "materials/models/props/terror") {
                if stem.contains("incendiary_ammo") || stem.contains("explosive_ammo") {
                    sig.targets.insert("item:ammo_upgrade");
                }
                return;
            }
            if let Some(rest) = dir
                .strip_prefix("materials/models/v_models/weapons/")
                .or_else(|| dir.strip_prefix("materials/models/w_models/weapons/"))
                .or_else(|| dir.strip_prefix("materials/models/weapons/"))
            {
                if let Some(target) = match_weapon_material_path(rest, stem) {
                    sig.targets.insert(target);
                }
            }
            return;
        }

        sig.has_world_texture = true;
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

    let mut tag_set: HashSet<&'static str> = HashSet::new();
    let is_campaign = sig.bsp_count >= 2;
    let is_map_pack = sig.bsp_count > 0;
    let has_any_model =
        sig.has_character_or_entity_model || sig.has_prop_model || sig.has_other_model;

    if is_campaign {
        tag_set.insert("content:campaign");
    } else if sig.bsp_count > 0 {
        tag_set.insert("content:map");
    }

    if sig.has_mode {
        tag_set.insert("content:mutation");
    }

    if is_map_pack {
        // Custom campaigns/maps normally bundle level props, textures, sounds, and finale VScripts;
        // avoid flooding campaign cards with generic asset tags unless they explicitly ship a mutation
        // or replace core entities (survivors/infected/weapons).
        for target in &sig.targets {
            if target.starts_with("survivor:")
                || target.starts_with("infected:")
                || target.starts_with("weapon:")
            {
                tag_set.insert(*target);
            }
        }
    } else {
        for target in &sig.targets {
            tag_set.insert(*target);
        }

        if sig.has_character_or_entity_model || sig.has_other_model {
            tag_set.insert("content:model");
        } else if sig.has_prop_model {
            tag_set.insert("content:prop");
        }

        if sig.has_audio || (sig.has_soundscript && !sig.has_music) {
            tag_set.insert("content:sound");
        }
        if sig.has_music {
            tag_set.insert("content:music");
        }

        // Retexture/skin when model materials exist WITHOUT accompanying .mdl files,
        // or when world/environment textures exist.
        if sig.has_world_texture || (sig.has_model_material && !has_any_model) {
            tag_set.insert("content:texture");
        }

        if sig.has_animation {
            tag_set.insert("content:animation");
        }
        if sig.has_vscript {
            tag_set.insert("content:vscript");
        }
        if sig.has_regular_script {
            tag_set.insert("content:script");
        }

        // Companion VGUI icons (e.g. Rochelle portrait shipped with Rochelle model) only emit UI
        // when not paired with a character/weapon model.
        if sig.has_ui_resource
            || sig.has_vgui_general
            || (sig.has_vgui_companion && !sig.has_character_or_entity_model)
        {
            tag_set.insert("content:ui");
        }

        if sig.has_particle {
            tag_set.insert("content:particle");
        }
        if sig.has_skybox {
            tag_set.insert("content:skybox");
        }
        if sig.has_color_correction {
            tag_set.insert("content:color_correction");
        }
        if sig.has_flashlight {
            tag_set.insert("content:flashlight");
        }
        if sig.has_video {
            tag_set.insert("content:video");
        }
        if sig.has_font {
            tag_set.insert("content:font");
        }
        if sig.has_localization {
            tag_set.insert("content:localization");
        }
        if sig.has_decal {
            tag_set.insert("content:decal");
        }
    }

    CANONICAL_TAG_ORDER
        .iter()
        .copied()
        .filter(|tag| tag_set.contains(tag))
        .map(str::to_owned)
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rochelle_model_and_sound_pack_without_false_texture_or_ui_noise() {
        let tags = detect_vpk_content_tags([
            "addoninfo.txt",
            "addonimage.jpg",
            "models/survivors/survivor_producer.mdl",
            "models/survivors/survivor_producer.vvd",
            "models/survivors/survivor_producer.dx90.vtx",
            "models/weapons/arms/v_arms_producer_new.mdl",
            "materials/models/custom_anime/rochelle_hair.vtf",
            "materials/models/custom_anime/rochelle_hair.vmt",
            "materials/vgui/s_panel_producer.vtf",
            "materials/vgui/select_producer.vtf",
            "sound/player/survivor/voice/producer/worldc1m1b01.wav",
        ]);
        assert_eq!(
            tags,
            vec![
                "survivor:rochelle".to_string(),
                "content:model".to_string(),
                "content:sound".to_string(),
            ]
        );
    }

    #[test]
    fn detects_all_l4d1_and_l4d2_survivors_including_zoey_teengirl_voice() {
        assert_eq!(
            detect_vpk_content_tags(["sound/player/survivor/voice/teengirl/hello.wav"]),
            vec!["survivor:zoey", "content:sound"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "models/survivors/survivor_namvet.mdl",
                "models/survivors/survivor_manager.mdl",
                "models/survivors/survivor_biker_light.mdl",
                "models/survivors/survivor_gambler.mdl",
                "models/survivors/survivor_coach.mdl",
                "models/survivors/survivor_mechanic.mdl",
            ]),
            vec![
                "survivor:nick",
                "survivor:coach",
                "survivor:ellis",
                "survivor:bill",
                "survivor:louis",
                "survivor:francis",
                "content:model",
            ]
        );
    }

    #[test]
    fn distinguishes_all_four_shotguns_and_smgs_cleanly() {
        assert_eq!(
            detect_vpk_content_tags([
                "models/v_models/v_pumpshotgun.mdl",
                "models/w_models/weapons/w_shotgun.mdl",
                "sound/weapons/shotgun/gunfire/shotgun_fire_1.wav",
            ]),
            vec!["weapon:pump_shotgun", "content:model", "content:sound"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "models/v_models/v_shotgun_chrome.mdl",
                "models/w_models/weapons/w_pumpshotgun_a.mdl",
            ]),
            vec!["weapon:chrome_shotgun", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "models/v_models/v_autoshotgun.mdl",
                "models/w_models/weapons/w_autoshot_m4super.mdl",
            ]),
            vec!["weapon:auto_shotgun", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "models/v_models/v_shotgun_spas.mdl",
                "models/w_models/weapons/w_shotgun_spas.mdl",
            ]),
            vec!["weapon:combat_shotgun", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "models/v_models/v_silenced_smg.mdl",
                "models/w_models/weapons/w_smg_a.mdl",
                "sound/weapons/smg_silenced/gunfire/smg_fire_1.wav",
            ]),
            vec!["weapon:smg_silenced", "content:model", "content:sound"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_smg.mdl"]),
            vec!["weapon:smg", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_smg_mp5.mdl"]),
            vec!["weapon:smg_mp5", "content:model"]
        );
    }

    #[test]
    fn distinguishes_rifles_snipers_pistols_melees_and_items() {
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_rifle.mdl"]),
            vec!["weapon:rifle_m16", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_rifle_ak47.mdl"]),
            vec!["weapon:rifle_ak47", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_desert_rifle.mdl"]),
            vec!["weapon:rifle_desert", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_huntingrifle.mdl"]),
            vec!["weapon:hunting_rifle", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_sniper_military.mdl"]),
            vec!["weapon:sniper_military", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_pistolA.mdl"]),
            vec!["weapon:pistol", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/v_models/v_desert_eagle.mdl"]),
            vec!["weapon:pistol_magnum", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/weapons/melee/v_cricket_bat.mdl"]),
            vec!["weapon:melee_cricket_bat", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/weapons/melee/v_bat.mdl"]),
            vec!["weapon:melee_bat", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "models/v_models/v_molotov.mdl",
                "models/w_models/weapons/w_eq_bile_flask.mdl",
            ]),
            vec!["item:molotov", "item:bile_jar", "content:model"]
        );
    }

    #[test]
    fn detects_special_infected_and_music_and_vscript_and_retexture() {
        assert_eq!(
            detect_vpk_content_tags(["sound/music/tank/tank.wav", "sound/music/tank/taank.wav",]),
            vec!["infected:tank", "content:music"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "models/infected/hulk.mdl",
                "models/infected/witch_bride.mdl",
            ]),
            vec!["infected:tank", "infected:witch", "content:model"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "materials/models/v_models/weapons/shotgun/shotgun_chrome.vtf",
                "materials/models/v_models/weapons/shotgun/shotgun_chrome.vmt",
            ]),
            vec!["weapon:chrome_shotgun", "content:texture"]
        );
        assert_eq!(
            detect_vpk_content_tags(["modes/my_mutation.txt", "scripts/vscripts/my_mutation.nut",]),
            vec!["content:vscript", "content:mutation"]
        );
        assert_eq!(
            detect_vpk_content_tags(["models/survivors/anim_producer.mdl"]),
            vec!["survivor:rochelle", "content:animation"]
        );
    }

    #[test]
    fn detects_standalone_portrait_icons_as_ui_and_suppresses_campaign_asset_noise() {
        assert_eq!(
            detect_vpk_content_tags(["materials/vgui/s_panel_producer.vtf"]),
            vec!["survivor:rochelle", "content:ui"]
        );
        assert_eq!(
            detect_vpk_content_tags([
                "missions/chernobyl.txt",
                "maps/l4d2_chernobyl_01.bsp",
                "maps/l4d2_chernobyl_02.bsp",
                "models/props_chernobyl/reactor.mdl",
                "materials/chernobyl/wall.vtf",
                "sound/chernobyl/geiger.wav",
                "scripts/vscripts/chernobyl_finale.nut",
            ]),
            vec!["content:campaign"]
        );
        assert_eq!(
            detect_vpk_content_tags(["maps/custom_arena.bsp"]),
            vec!["content:map"]
        );
        assert_eq!(
            detect_vpk_content_tags(["addoninfo.txt", "data/payload.bin"]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn handles_windows_backslashes_and_mixed_case_and_misc_categories() {
        assert_eq!(
            detect_vpk_content_tags([
                r"Materials\Skybox\night_sky_bk.vtf",
                r"Materials\Effects\Flashlight001.vtf",
                r"Materials\Correction\cinematic.raw",
                r"Resource\my_font.ttf",
                r"Media\l4d2_background01.bik",
            ]),
            vec![
                "content:skybox",
                "content:color_correction",
                "content:flashlight",
                "content:video",
                "content:font",
            ]
        );
    }

    #[test]
    fn detects_real_world_l4d2_bacteria_css_materials_medical_sounds_and_hud_companions() {
        // All SI bacteria spawn music filenames without underscore before "bacteria"
        assert_eq!(
            detect_vpk_content_tags([
                "sound/music/bacteria/hunterbacteria.wav",
                "sound/music/bacteria/smokerbacteria.wav",
                "sound/music/bacteria/chargerbacteria.wav",
                "sound/music/bacteria/jockeybacteria.wav",
                "sound/music/bacteria/spitterbacteria.wav",
                "sound/music/bacteria/boomettebacteria.wav",
            ]),
            vec![
                "infected:hunter",
                "infected:smoker",
                "infected:boomer",
                "infected:charger",
                "infected:jockey",
                "infected:spitter",
                "content:music",
            ]
        );

        // CS:S weapon material subtrees, w_* dirs, upgrade ammo packs, nested melee dirs & nightstick
        assert_eq!(
            detect_vpk_content_tags([
                "materials/models/weapons/v_models/smg_mp5/mp5.vtf",
                "materials/models/weapons/w_models/w_snip_awp/awp.vtf",
                "materials/models/v_models/weapons/eq_incendiary_ammopack/box.vtf",
                "materials/models/weapons/melee/katana/blade.vtf",
                "materials/models/weapons/melee/nightstick.vtf",
            ]),
            vec![
                "weapon:smg_mp5",
                "weapon:sniper_awp",
                "weapon:melee_katana",
                "weapon:melee_tonfa",
                "item:ammo_upgrade",
                "content:texture",
            ]
        );

        // Variant infected/survivor material folders & arms subdirectories
        assert_eq!(
            detect_vpk_content_tags([
                "materials/models/infected/witch_bride/dress.vtf",
                "materials/models/infected/hulk_dlc3/body.vtf",
                "materials/models/survivors/survivor_biker/vest.vtf",
                "materials/models/weapons/arms/rochelle/sleeve.vtf",
            ]),
            vec![
                "survivor:rochelle",
                "survivor:francis",
                "infected:tank",
                "infected:witch",
                "content:texture",
            ]
        );

        // Medical item sounds under sound/player/items/ and sound/player/survivor/heal/
        assert_eq!(
            detect_vpk_content_tags([
                "sound/player/items/adrenaline/adrenaline_cap_off.wav",
                "sound/player/items/pain_pills/pills_use_1.wav",
                "sound/player/survivor/heal/bandaging_1.wav",
            ]),
            vec![
                "item:medkit",
                "item:pain_pills",
                "item:adrenaline",
                "content:sound",
            ]
        );

        // Melee & auto_shotgun HUD icons paired with weapon models must NOT emit false content:ui
        assert_eq!(
            detect_vpk_content_tags([
                "models/weapons/melee/v_katana.mdl",
                "materials/vgui/hud/melee_katana.vtf",
                "models/v_models/v_autoshotgun.mdl",
                "materials/vgui/hud/auto_shotgun.vtf",
            ]),
            vec![
                "weapon:auto_shotgun",
                "weapon:melee_katana",
                "content:model"
            ]
        );

        // Carryable viewmodels & deployed upgrade ammo props
        assert_eq!(
            detect_vpk_content_tags([
                "models/v_models/v_gascan.mdl",
                "models/v_models/v_gnome.mdl",
                "models/props/terror/incendiary_ammo.mdl",
            ]),
            vec![
                "item:ammo_upgrade",
                "item:gascan",
                "item:gnome",
                "content:model"
            ]
        );
    }

    #[test]
    fn distinguishes_single_map_mission_and_mission_only_patch_and_resource_ui() {
        // 1-map survival/scavenge VPK with missions/*.txt stays content:map, not content:campaign
        assert_eq!(
            detect_vpk_content_tags([
                "missions/custom_survival.txt",
                "maps/custom_survival_arena.bsp",
            ]),
            vec!["content:map"]
        );

        // Mission-only localization patch (0 .bsp) preserves content:localization and does NOT emit campaign
        assert_eq!(
            detect_vpk_content_tags(
                ["missions/campaign_patch.txt", "resource/valve_schinese.txt",]
            ),
            vec!["content:localization"]
        );

        // .res files with l4d360ui_ prefix classify as UI rather than localization
        assert_eq!(
            detect_vpk_content_tags(["resource/ui/l4d360ui_mainmenu.res"]),
            vec!["content:ui"]
        );
    }
}
