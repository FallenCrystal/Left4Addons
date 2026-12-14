use crate::dummy::is_dummy_archive;
use crate::reader::{parse_vpk, VpkReadError};
use std::path::Path;

macro_rules! define_tags {
    ($(($variant:ident, $id:literal)),+ $(,)?) => {
        #[repr(u8)]
        #[derive(Copy, Clone, Debug, PartialEq, Eq)]
        enum Tag {
            $($variant,)+
        }

        /// Canonical ordering of detected content tags:
        /// 1. Survivors (L4D2 then L4D1)
        /// 2. Special & Common Infected
        /// 3. Weapons (Shotguns -> SMGs -> Rifles -> Snipers -> Heavy -> Pistols -> Melees)
        /// 4. Items (Medical -> Throwables -> Upgrades -> Carryables)
        /// 5. Content / Asset types
        const CANONICAL_TAG_ORDER: &[&str] = &[$($id,)+];
    };
}

define_tags!(
    // L4D2 Survivors
    (SurvivorNick, "survivor:nick"),
    (SurvivorRochelle, "survivor:rochelle"),
    (SurvivorCoach, "survivor:coach"),
    (SurvivorEllis, "survivor:ellis"),
    // L4D1 Survivors
    (SurvivorBill, "survivor:bill"),
    (SurvivorZoey, "survivor:zoey"),
    (SurvivorLouis, "survivor:louis"),
    (SurvivorFrancis, "survivor:francis"),
    // Infected
    (InfectedTank, "infected:tank"),
    (InfectedWitch, "infected:witch"),
    (InfectedHunter, "infected:hunter"),
    (InfectedSmoker, "infected:smoker"),
    (InfectedBoomer, "infected:boomer"),
    (InfectedCharger, "infected:charger"),
    (InfectedJockey, "infected:jockey"),
    (InfectedSpitter, "infected:spitter"),
    (InfectedCommon, "infected:common"),
    // Shotguns
    (WeaponPumpShotgun, "weapon:pump_shotgun"),
    (WeaponChromeShotgun, "weapon:chrome_shotgun"),
    (WeaponAutoShotgun, "weapon:auto_shotgun"),
    (WeaponCombatShotgun, "weapon:combat_shotgun"),
    // SMGs
    (WeaponSmg, "weapon:smg"),
    (WeaponSmgSilenced, "weapon:smg_silenced"),
    (WeaponSmgMp5, "weapon:smg_mp5"),
    // Rifles
    (WeaponRifleM16, "weapon:rifle_m16"),
    (WeaponRifleAk47, "weapon:rifle_ak47"),
    (WeaponRifleDesert, "weapon:rifle_desert"),
    (WeaponRifleSg552, "weapon:rifle_sg552"),
    (WeaponRifleM60, "weapon:rifle_m60"),
    // Snipers
    (WeaponHuntingRifle, "weapon:hunting_rifle"),
    (WeaponSniperMilitary, "weapon:sniper_military"),
    (WeaponSniperScout, "weapon:sniper_scout"),
    (WeaponSniperAwp, "weapon:sniper_awp"),
    // Heavy / Special
    (WeaponGrenadeLauncher, "weapon:grenade_launcher"),
    (WeaponChainsaw, "weapon:chainsaw"),
    // Pistols
    (WeaponPistol, "weapon:pistol"),
    (WeaponPistolMagnum, "weapon:pistol_magnum"),
    // Melees
    (WeaponMeleeFireaxe, "weapon:melee_fireaxe"),
    (WeaponMeleeKatana, "weapon:melee_katana"),
    (WeaponMeleeMachete, "weapon:melee_machete"),
    (WeaponMeleeCrowbar, "weapon:melee_crowbar"),
    (WeaponMeleeBat, "weapon:melee_bat"),
    (WeaponMeleeCricketBat, "weapon:melee_cricket_bat"),
    (WeaponMeleeFryingPan, "weapon:melee_frying_pan"),
    (WeaponMeleeGuitar, "weapon:melee_guitar"),
    (WeaponMeleeTonfa, "weapon:melee_tonfa"),
    (WeaponMeleeGolfclub, "weapon:melee_golfclub"),
    (WeaponMeleeKnife, "weapon:melee_knife"),
    (WeaponMeleePitchfork, "weapon:melee_pitchfork"),
    (WeaponMeleeShovel, "weapon:melee_shovel"),
    (WeaponMeleeRiotshield, "weapon:melee_riotshield"),
    // Items
    (ItemMedkit, "item:medkit"),
    (ItemDefibrillator, "item:defibrillator"),
    (ItemPainPills, "item:pain_pills"),
    (ItemAdrenaline, "item:adrenaline"),
    (ItemMolotov, "item:molotov"),
    (ItemPipeBomb, "item:pipe_bomb"),
    (ItemBileJar, "item:bile_jar"),
    (ItemAmmoUpgrade, "item:ammo_upgrade"),
    (ItemGascan, "item:gascan"),
    (ItemGnome, "item:gnome"),
    (ItemCola, "item:cola"),
    // Content types
    (ContentCampaign, "content:campaign"),
    (ContentMap, "content:map"),
    (ContentModel, "content:model"),
    (ContentSound, "content:sound"),
    (ContentMusic, "content:music"),
    (ContentTexture, "content:texture"),
    (ContentAnimation, "content:animation"),
    (ContentVscript, "content:vscript"),
    (ContentMutation, "content:mutation"),
    (ContentScript, "content:script"),
    (ContentUi, "content:ui"),
    (ContentParticle, "content:particle"),
    (ContentSkybox, "content:skybox"),
    (ContentColorCorrection, "content:color_correction"),
    (ContentFlashlight, "content:flashlight"),
    (ContentVideo, "content:video"),
    (ContentFont, "content:font"),
    (ContentLocalization, "content:localization"),
    (ContentDecal, "content:decal"),
    (ContentProp, "content:prop"),
);

impl Tag {
    #[inline]
    fn is_melee(self) -> bool {
        (self as u8) >= (Tag::WeaponMeleeFireaxe as u8)
            && (self as u8) <= (Tag::WeaponMeleeRiotshield as u8)
    }
}

const _: () = assert!(CANONICAL_TAG_ORDER.len() <= u128::BITS as usize);

#[derive(Default, Copy, Clone)]
struct TagSet(u128);

impl TagSet {
    #[inline]
    fn insert(&mut self, tag: Tag) {
        self.0 |= 1u128 << (tag as u8);
    }

    #[inline]
    fn retain_campaign_entities(self) -> Self {
        const ENTITY_MASK: u128 = (1u128 << (Tag::ItemMedkit as u8)) - 1;
        Self(self.0 & ENTITY_MASK)
    }

    fn into_vec(self) -> Vec<String> {
        let mut bits = self.0;
        let mut out = Vec::with_capacity(bits.count_ones() as usize);
        while bits != 0 {
            let idx = bits.trailing_zeros() as usize;
            out.push(CANONICAL_TAG_ORDER[idx].to_owned());
            bits &= bits - 1;
        }
        out
    }
}

#[derive(Default)]
struct ContentSignals {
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

struct WeaponRule {
    tag: Tag,
    prefixes: &'static [&'static str],
    exacts: &'static [&'static str],
}

const fn rule(
    tag: Tag,
    prefixes: &'static [&'static str],
    exacts: &'static [&'static str],
) -> WeaponRule {
    WeaponRule {
        tag,
        prefixes,
        exacts,
    }
}

// Ordered from specific variants to generic base names (e.g. `shotgun_chrome` before `shotgun`,
// `smg_silenced`/`smg_mp5` before `smg`, `rifle_ak47`/`rifle_b` before `rifle`, `cricket_bat` before `bat`).
const WEAPON_ITEM_RULES: &[WeaponRule] = &[
    // Shotguns
    rule(
        Tag::WeaponChromeShotgun,
        &["shotgun_chrome", "chrome_shotgun", "pumpshotgun_a"],
        &[],
    ),
    rule(
        Tag::WeaponCombatShotgun,
        &["shotgun_spas", "auto_shotgun_spas"],
        &["spas", "spas12"],
    ),
    rule(
        Tag::WeaponAutoShotgun,
        &["autoshotgun", "auto_shotgun", "autoshot_m4super"],
        &[],
    ),
    rule(
        Tag::WeaponPumpShotgun,
        &["pumpshotgun", "pump_shotgun"],
        &["shotgun"],
    ),
    // SMGs
    rule(
        Tag::WeaponSmgSilenced,
        &["silenced_smg", "smg_silenced", "smg_a"],
        &["mac10"],
    ),
    rule(
        Tag::WeaponSmgMp5,
        &["smg_mp5", "rif_mp5", "mp5navy"],
        &["mp5"],
    ),
    rule(Tag::WeaponSmg, &["smg_uzi"], &["smg", "uzi"]),
    // Rifles
    rule(Tag::WeaponRifleAk47, &["rifle_ak47", "ak47"], &[]),
    rule(
        Tag::WeaponRifleDesert,
        &["desert_rifle", "rifle_desert", "rifle_b"],
        &["scar"],
    ),
    rule(
        Tag::WeaponRifleSg552,
        &["rifle_sg552", "rif_sg552", "sg552"],
        &[],
    ),
    rule(
        Tag::WeaponRifleM60,
        &["rifle_m60", "machinegun_m60", "m60"],
        &[],
    ),
    rule(
        Tag::WeaponRifleM16,
        &["rifle_m16", "rifle_m16a2"],
        &["rifle", "m16", "m16a2"],
    ),
    // Snipers
    rule(
        Tag::WeaponHuntingRifle,
        &["huntingrifle", "hunting_rifle", "sniper_mini14", "sniper_a"],
        &["mini14"],
    ),
    rule(Tag::WeaponSniperMilitary, &["sniper_military"], &[]),
    rule(
        Tag::WeaponSniperScout,
        &["snip_scout", "sniper_scout"],
        &["scout"],
    ),
    rule(Tag::WeaponSniperAwp, &["snip_awp", "sniper_awp"], &["awp"]),
    // Heavy / Special
    rule(
        Tag::WeaponGrenadeLauncher,
        &["grenade_launcher", "he_grenade"],
        &[],
    ),
    rule(Tag::WeaponChainsaw, &["chainsaw"], &[]),
    // Pistols
    rule(
        Tag::WeaponPistolMagnum,
        &["desert_eagle", "pistol_magnum"],
        &["magnum", "deagle"],
    ),
    rule(
        Tag::WeaponPistol,
        &["pistol_a", "pistol_b", "dual_pistol", "dual_pistola"],
        &["pistol", "pistola", "pistol_dual"],
    ),
    // Melees
    rule(Tag::WeaponMeleeFireaxe, &["fireaxe"], &["axe"]),
    rule(Tag::WeaponMeleeKatana, &["katana"], &[]),
    rule(Tag::WeaponMeleeMachete, &["machete"], &[]),
    rule(Tag::WeaponMeleeCrowbar, &["crowbar"], &[]),
    rule(
        Tag::WeaponMeleeCricketBat,
        &["cricket_bat", "cricketbat"],
        &[],
    ),
    rule(Tag::WeaponMeleeBat, &["baseball_bat"], &["bat"]),
    rule(Tag::WeaponMeleeFryingPan, &["frying_pan"], &["pan"]),
    rule(Tag::WeaponMeleeGuitar, &["electric_guitar"], &["guitar"]),
    rule(Tag::WeaponMeleeTonfa, &["tonfa", "nightstick"], &[]),
    rule(Tag::WeaponMeleeGolfclub, &["golfclub", "golf_club"], &[]),
    rule(Tag::WeaponMeleeKnife, &["knife_t"], &["knife"]),
    rule(Tag::WeaponMeleePitchfork, &["pitchfork"], &[]),
    rule(Tag::WeaponMeleeShovel, &["shovel"], &[]),
    rule(
        Tag::WeaponMeleeRiotshield,
        &["riotshield", "riot_shield"],
        &[],
    ),
    // Items
    rule(Tag::ItemMedkit, &["medkit", "first_aid_kit"], &[]),
    rule(Tag::ItemDefibrillator, &["defibrillator", "defib"], &[]),
    rule(Tag::ItemPainPills, &["painpills", "pain_pills"], &[]),
    rule(Tag::ItemAdrenaline, &["adrenaline"], &[]),
    rule(Tag::ItemMolotov, &["molotov"], &[]),
    rule(
        Tag::ItemPipeBomb,
        &["pipebomb", "pipe_bomb", "hegrenade"],
        &[],
    ),
    rule(
        Tag::ItemBileJar,
        &["bile_flask", "bile_jar", "vomitjar", "ceda_jar"],
        &[],
    ),
    rule(
        Tag::ItemAmmoUpgrade,
        &[
            "incendiary_ammopack",
            "explosive_ammopack",
            "upgradepack_incendiary",
            "upgradepack_explosive",
            "ammopack",
        ],
        &[],
    ),
    rule(Tag::ItemCola, &["cola", "cola_bottles"], &[]),
    rule(Tag::ItemGascan, &["gascan", "gas_can"], &[]),
    rule(Tag::ItemGnome, &["gnome"], &[]),
];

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

fn strip_dir_prefix<'a>(dir: &'a str, prefix: &str) -> Option<&'a str> {
    if dir == prefix {
        Some("")
    } else {
        dir.strip_prefix(prefix)?.strip_prefix('/')
    }
}

fn split_path_parts(norm: &str) -> (&str, &str, &str, &str) {
    let (dir, file) = norm.rsplit_once('/').unwrap_or(("", norm));
    let (raw_stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    let base_stem = if ext == "vtx" {
        raw_stem
            .strip_suffix(".dx90")
            .or_else(|| raw_stem.strip_suffix(".dx80"))
            .or_else(|| raw_stem.strip_suffix(".sw"))
            .or_else(|| raw_stem.strip_suffix(".xbox"))
            .unwrap_or(raw_stem)
    } else {
        raw_stem
    };
    (dir, file, base_stem, ext)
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

fn strip_vw_prefix(stem: &str) -> Option<&str> {
    stem.strip_prefix("v_melee_")
        .or_else(|| stem.strip_prefix("w_melee_"))
        .or_else(|| stem.strip_prefix("v_eq_"))
        .or_else(|| stem.strip_prefix("w_eq_"))
        .or_else(|| stem.strip_prefix("v_"))
        .or_else(|| stem.strip_prefix("w_"))
}

fn match_weapon_or_item_key(key: &str, allow_prefix: bool) -> Option<Tag> {
    for rule in WEAPON_ITEM_RULES {
        let matched = if allow_prefix {
            rule.prefixes.iter().any(|p| exact_or_prefix(key, p)) || rule.exacts.contains(&key)
        } else {
            rule.prefixes.contains(&key) || rule.exacts.contains(&key)
        };
        if matched {
            return Some(rule.tag);
        }
    }
    None
}

fn match_survivor_name(token: &str) -> Option<Tag> {
    match token {
        "gambler" | "nick" => Some(Tag::SurvivorNick),
        "producer" | "rochelle" => Some(Tag::SurvivorRochelle),
        "coach" => Some(Tag::SurvivorCoach),
        "mechanic" | "ellis" => Some(Tag::SurvivorEllis),
        "namvet" | "bill" => Some(Tag::SurvivorBill),
        "teenangst" | "teengirl" | "zoey" => Some(Tag::SurvivorZoey),
        "manager" | "louis" => Some(Tag::SurvivorLouis),
        "biker" | "francis" => Some(Tag::SurvivorFrancis),
        _ => None,
    }
}

fn match_survivor_in_stem(stem: &str) -> Option<Tag> {
    stem.split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(match_survivor_name)
}

fn match_special_infected_token(token: &str) -> Option<Tag> {
    match token {
        "hulk" | "tank" => Some(Tag::InfectedTank),
        "witch" => Some(Tag::InfectedWitch),
        "hunter" => Some(Tag::InfectedHunter),
        "smoker" => Some(Tag::InfectedSmoker),
        "boomer" | "boomette" => Some(Tag::InfectedBoomer),
        "charger" => Some(Tag::InfectedCharger),
        "jockey" => Some(Tag::InfectedJockey),
        "spitter" => Some(Tag::InfectedSpitter),
        _ => None,
    }
}

fn match_infected_stem(stem: &str) -> Option<Tag> {
    if stem.contains("boomer") || stem.contains("boomette") {
        return Some(Tag::InfectedBoomer);
    }
    for part in stem.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part == "common" {
            return Some(Tag::InfectedCommon);
        }
        if let Some(tag) = match_special_infected_token(part) {
            return Some(tag);
        }
    }
    None
}

fn match_bacteria_stem(stem: &str) -> Option<Tag> {
    if let Some((prefix, _)) = stem.split_once("bacteria") {
        let cleaned = prefix.trim_end_matches(['_', '-']);
        if let Some(inf) =
            match_special_infected_token(cleaned).or_else(|| match_infected_stem(cleaned))
        {
            return Some(inf);
        }
    }
    match_infected_stem(stem)
}

fn match_weapon_or_item_model(dir: &str, stem: &str) -> Option<Tag> {
    if let Some(key) = strip_vw_prefix(stem) {
        if let Some(tag) = match_weapon_or_item_key(key, true) {
            return Some(tag);
        }
    }
    if dir_is_or_under(dir, "models/props/terror")
        && (exact_or_prefix(stem, "incendiary_ammo") || exact_or_prefix(stem, "explosive_ammo"))
    {
        return Some(Tag::ItemAmmoUpgrade);
    }
    if dir_is_or_under(dir, "models/props_junk") {
        if stem.starts_with("gascan") {
            return Some(Tag::ItemGascan);
        }
        if exact_or_prefix(stem, "gnome") {
            return Some(Tag::ItemGnome);
        }
    }
    None
}

fn match_weapon_script(dir: &str, stem: &str) -> Option<Tag> {
    if dir == "scripts/melee" {
        return match_weapon_or_item_key(stem, false).filter(|t| t.is_melee());
    }
    if dir == "scripts" {
        return stem
            .strip_prefix("weapon_")
            .and_then(|key| match_weapon_or_item_key(key, false));
    }
    None
}

fn match_melee_or_chainsaw_token(text: &str) -> Option<Tag> {
    if text.contains("chainsaw") {
        Some(Tag::WeaponChainsaw)
    } else if text.contains("fireaxe") || contains_token(text, "axe") {
        Some(Tag::WeaponMeleeFireaxe)
    } else if text.contains("katana") {
        Some(Tag::WeaponMeleeKatana)
    } else if text.contains("machete") {
        Some(Tag::WeaponMeleeMachete)
    } else if text.contains("crowbar") {
        Some(Tag::WeaponMeleeCrowbar)
    } else if text.contains("cricket") {
        Some(Tag::WeaponMeleeCricketBat)
    } else if text.contains("baseball") || contains_token(text, "bat") {
        Some(Tag::WeaponMeleeBat)
    } else if text.contains("frying_pan") || contains_token(text, "pan") {
        Some(Tag::WeaponMeleeFryingPan)
    } else if text.contains("guitar") {
        Some(Tag::WeaponMeleeGuitar)
    } else if text.contains("tonfa") || text.contains("nightstick") {
        Some(Tag::WeaponMeleeTonfa)
    } else if text.contains("golf") {
        Some(Tag::WeaponMeleeGolfclub)
    } else if text.contains("knife") {
        Some(Tag::WeaponMeleeKnife)
    } else if text.contains("pitchfork") {
        Some(Tag::WeaponMeleePitchfork)
    } else if text.contains("shovel") {
        Some(Tag::WeaponMeleeShovel)
    } else if text.contains("riotshield") || text.contains("shield") {
        Some(Tag::WeaponMeleeRiotshield)
    } else {
        None
    }
}

fn match_weapon_material_path(rest_after_weapons: &str, stem: &str) -> Option<Tag> {
    let trimmed = strip_dir_prefix(rest_after_weapons, "v_models")
        .or_else(|| strip_dir_prefix(rest_after_weapons, "w_models"))
        .unwrap_or(rest_after_weapons);
    let mut parts = trimmed.split('/').filter(|s| !s.is_empty());
    let raw_subdir = parts.next().unwrap_or("");
    let subdir = strip_vw_prefix(raw_subdir)
        .or_else(|| raw_subdir.strip_prefix("eq_"))
        .unwrap_or(raw_subdir);
    let clean_stem = strip_vw_prefix(stem).unwrap_or(stem);

    let by_shared_dir = match subdir {
        "shotgun" => {
            if stem.contains("chrome") {
                Some(Tag::WeaponChromeShotgun)
            } else if stem.contains("spas") {
                Some(Tag::WeaponCombatShotgun)
            } else if stem.contains("autoshot") || stem.contains("m4super") {
                Some(Tag::WeaponAutoShotgun)
            } else if stem.contains("shotgun") || stem.contains("pump") {
                Some(Tag::WeaponPumpShotgun)
            } else {
                None
            }
        }
        "auto_shotgun" | "autoshotgun" => {
            if stem.contains("spas") {
                Some(Tag::WeaponCombatShotgun)
            } else {
                Some(Tag::WeaponAutoShotgun)
            }
        }
        "smg" => {
            if stem.contains("silenced") || exact_or_prefix(clean_stem, "smg_a") {
                Some(Tag::WeaponSmgSilenced)
            } else if stem.contains("mp5") {
                Some(Tag::WeaponSmgMp5)
            } else if stem.contains("smg") || stem.contains("uzi") {
                Some(Tag::WeaponSmg)
            } else {
                None
            }
        }
        "rifle" => {
            if stem.contains("ak47") {
                Some(Tag::WeaponRifleAk47)
            } else if stem.contains("desert")
                || contains_token(stem, "scar")
                || exact_or_prefix(clean_stem, "rifle_b")
            {
                Some(Tag::WeaponRifleDesert)
            } else if stem.contains("sg552") {
                Some(Tag::WeaponRifleSg552)
            } else if stem.contains("m60") {
                Some(Tag::WeaponRifleM60)
            } else if stem.contains("m16") || exact_or_prefix(clean_stem, "rifle") {
                Some(Tag::WeaponRifleM16)
            } else {
                None
            }
        }
        "sniper" => {
            if stem.contains("military") {
                Some(Tag::WeaponSniperMilitary)
            } else if stem.contains("scout") {
                Some(Tag::WeaponSniperScout)
            } else if stem.contains("awp") {
                Some(Tag::WeaponSniperAwp)
            } else if stem.contains("hunting")
                || stem.contains("mini14")
                || exact_or_prefix(clean_stem, "sniper_a")
                || clean_stem == "sniper"
            {
                Some(Tag::WeaponHuntingRifle)
            } else {
                None
            }
        }
        "pistol" => {
            if stem.contains("deagle") || stem.contains("desert_eagle") || stem.contains("magnum") {
                Some(Tag::WeaponPistolMagnum)
            } else if stem.contains("pistol") || stem.contains("p220") {
                Some(Tag::WeaponPistol)
            } else {
                None
            }
        }
        "melee" => parts
            .find_map(match_melee_or_chainsaw_token)
            .or_else(|| match_melee_or_chainsaw_token(stem)),
        "" => None,
        other => match_weapon_or_item_key(other, false),
    };

    by_shared_dir.or_else(|| match_weapon_or_item_key(clean_stem, true))
}

fn match_vgui_weapon_icon(stem: &str) -> Option<Tag> {
    let without_prefix = stem
        .strip_prefix("icon_melee_")
        .or_else(|| stem.strip_prefix("icon_weapon_"))
        .or_else(|| stem.strip_prefix("icon_"))
        .or_else(|| stem.strip_prefix("weapon_"))
        .or_else(|| stem.strip_prefix("melee_"))
        .unwrap_or(stem);
    let cleaned = without_prefix
        .strip_suffix("_small")
        .or_else(|| without_prefix.strip_suffix("_s"))
        .unwrap_or(without_prefix);
    match_weapon_or_item_key(cleaned, false)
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
    if dir_is_or_under(dir, "scripts/vscripts") {
        if matches!(ext, "nut" | "nuc") {
            sig.direct_content.insert(Tag::ContentVscript);
        }
        return;
    }
    if dir_is_or_under(dir, "scripts") {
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
        return;
    }
    if dir_is_or_under(dir, "cfg") && ext == "cfg" {
        sig.direct_content.insert(Tag::ContentScript);
        return;
    }

    // 3. Models & Animations
    if dir_is_or_under(dir, "models") {
        let is_anim_ext = ext == "ani";
        if !is_anim_ext && !matches!(ext, "mdl" | "vvd" | "vtx" | "phy") {
            return;
        }

        if dir_is_or_under(dir, "models/survivors") {
            if let Some(surv) = match_survivor_in_stem(stem) {
                sig.targets.insert(surv);
            }
            if is_anim_ext || stem.starts_with("anim_") || stem.starts_with("gestures_") {
                sig.direct_content.insert(Tag::ContentAnimation);
            } else {
                sig.has_character_or_entity_model = true;
            }
            return;
        }
        if dir_is_or_under(dir, "models/weapons/arms") {
            if let Some(surv) = match_survivor_in_stem(stem) {
                sig.targets.insert(surv);
            }
            if is_anim_ext {
                sig.direct_content.insert(Tag::ContentAnimation);
            } else {
                sig.has_character_or_entity_model = true;
            }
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
            if is_anim_ext || stem.starts_with("anim_") {
                sig.direct_content.insert(Tag::ContentAnimation);
            } else {
                sig.has_character_or_entity_model = true;
            }
            return;
        }
        if stem.starts_with("v_claw_") {
            if let Some(inf) = match_infected_stem(stem) {
                sig.targets.insert(inf);
            }
            if is_anim_ext {
                sig.direct_content.insert(Tag::ContentAnimation);
            } else {
                sig.has_character_or_entity_model = true;
            }
            return;
        }
        if let Some(target) = match_weapon_or_item_model(dir, stem) {
            sig.targets.insert(target);
            if is_anim_ext {
                sig.direct_content.insert(Tag::ContentAnimation);
            } else {
                sig.has_character_or_entity_model = true;
            }
            return;
        }
        if is_anim_ext {
            sig.direct_content.insert(Tag::ContentAnimation);
        } else if dir_is_or_under(dir, "models/props") || dir.starts_with("models/props_") {
            sig.has_prop_model = true;
        } else {
            sig.has_other_model = true;
        }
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
        return;
    }

    // 6. Particles
    if dir_is_or_under(dir, "particles") && ext == "pcf" {
        sig.direct_content.insert(Tag::ContentParticle);
        return;
    }

    // 7. Resource (Fonts, UI Layouts/Schemes, Localization/Captions)
    if dir_is_or_under(dir, "resource") {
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
        return;
    }

    // 8. Media (Background Menu Videos)
    if dir_is_or_under(dir, "media") && matches!(ext, "bik" | "webm") {
        sig.direct_content.insert(Tag::ContentVideo);
        return;
    }

    // 9. Materials (Textures, Skybox, Color Correction, Flashlight, VGUI, Decals, Particles, Model Skins)
    if dir_is_or_under(dir, "materials") {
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
        if dir_is_or_under(dir, "materials/particle") || dir_is_or_under(dir, "materials/particles")
        {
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
        if dir_is_or_under(dir, "materials/decals") || dir_is_or_under(dir, "materials/vgui/logos")
        {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_cases(cases: &[(&[&str], &[&str])]) {
        for (paths, expected) in cases {
            let actual = detect_vpk_content_tags(paths.iter().copied());
            let want: Vec<String> = expected.iter().map(|s| (*s).to_owned()).collect();
            assert_eq!(actual, want, "paths: {paths:?}");
        }
    }

    #[test]
    fn detects_survivors_infected_bacteria_and_animations() {
        assert_cases(&[
            (
                &[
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
                ],
                &["survivor:rochelle", "content:model", "content:sound"],
            ),
            (
                &["sound/player/survivor/voice/teengirl/hello.wav"],
                &["survivor:zoey", "content:sound"],
            ),
            (
                &[
                    "models/survivors/survivor_namvet.mdl",
                    "models/survivors/survivor_manager.mdl",
                    "models/survivors/survivor_biker_light.mdl",
                    "models/survivors/survivor_gambler.mdl",
                    "models/survivors/survivor_coach.mdl",
                    "models/survivors/survivor_mechanic.mdl",
                ],
                &[
                    "survivor:nick",
                    "survivor:coach",
                    "survivor:ellis",
                    "survivor:bill",
                    "survivor:louis",
                    "survivor:francis",
                    "content:model",
                ],
            ),
            (
                &["models/survivors/anim_producer.mdl"],
                &["survivor:rochelle", "content:animation"],
            ),
            (
                &["models/infected/anim_common.mdl"],
                &["infected:common", "content:animation"],
            ),
            (
                &["models/props_vehicles/coach_bus.ani"],
                &["content:animation"],
            ),
            (
                &["sound/music/tank/tank.wav", "sound/music/tank/taank.wav"],
                &["infected:tank", "content:music"],
            ),
            (
                &[
                    "models/infected/hulk.mdl",
                    "models/infected/witch_bride.mdl",
                ],
                &["infected:tank", "infected:witch", "content:model"],
            ),
            (
                &[
                    "sound/music/bacteria/hunterbacteria.wav",
                    "sound/music/bacteria/smokerbacteria.wav",
                    "sound/music/bacteria/chargerbacteria.wav",
                    "sound/music/bacteria/jockeybacteria.wav",
                    "sound/music/bacteria/spitterbacteria.wav",
                    "sound/music/bacteria/boomettebacteria.wav",
                ],
                &[
                    "infected:hunter",
                    "infected:smoker",
                    "infected:boomer",
                    "infected:charger",
                    "infected:jockey",
                    "infected:spitter",
                    "content:music",
                ],
            ),
            (
                &[
                    "materials/models/infected/witch_bride/dress.vtf",
                    "materials/models/infected/hulk_dlc3/body.vtf",
                    "materials/models/survivors/survivor_biker/vest.vtf",
                    "materials/models/weapons/arms/rochelle/sleeve.vtf",
                ],
                &[
                    "survivor:rochelle",
                    "survivor:francis",
                    "infected:tank",
                    "infected:witch",
                    "content:texture",
                ],
            ),
        ]);
    }

    #[test]
    fn distinguishes_weapons_items_materials_sounds_and_hud_icons() {
        assert_cases(&[
            (
                &[
                    "models/v_models/v_pumpshotgun.mdl",
                    "models/w_models/weapons/w_shotgun.mdl",
                    "sound/weapons/shotgun/gunfire/shotgun_fire_1.wav",
                ],
                &["weapon:pump_shotgun", "content:model", "content:sound"],
            ),
            (
                &[
                    "models/v_models/v_shotgun_chrome.mdl",
                    "models/w_models/weapons/w_pumpshotgun_a.mdl",
                ],
                &["weapon:chrome_shotgun", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_autoshotgun.mdl",
                    "models/w_models/weapons/w_autoshot_m4super.mdl",
                ],
                &["weapon:auto_shotgun", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_shotgun_spas.mdl",
                    "models/w_models/weapons/w_shotgun_spas.mdl",
                    "materials/models/v_models/weapons/auto_shotgun/shotgun_spas.vtf",
                ],
                &["weapon:combat_shotgun", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_silenced_smg.mdl",
                    "models/w_models/weapons/w_smg_a.mdl",
                    "materials/models/v_models/weapons/smg/v_smg_a.vtf",
                    "sound/weapons/smg_silenced/gunfire/smg_fire_1.wav",
                ],
                &["weapon:smg_silenced", "content:model", "content:sound"],
            ),
            (
                &["models/v_models/v_smg.xbox.vtx"],
                &["weapon:smg", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_smg_mp5.mdl",
                    "models/w_models/weapons/w_rif_mp5.mdl",
                ],
                &["weapon:smg_mp5", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_rifle.mdl",
                    "materials/models/v_models/weapons/rifle/m16_scarred.vtf",
                ],
                &["weapon:rifle_m16", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_rifle_ak47.mdl",
                    "models/v_models/v_rifle_ak47.ani",
                    "materials/vgui/hud/icon_rifle_ak47_s.vtf",
                ],
                &["weapon:rifle_ak47", "content:model", "content:animation"],
            ),
            (
                &[
                    "models/v_models/v_desert_rifle.mdl",
                    "models/w_models/weapons/w_rifle_b.mdl",
                    "materials/models/w_models/weapons/rifle_b/w_rifle_b.vtf",
                ],
                &["weapon:rifle_desert", "content:model"],
            ),
            (
                &[
                    "models/w_models/weapons/w_rif_sg552.mdl",
                    "materials/models/weapons/v_models/rif_sg552.vtf",
                ],
                &["weapon:rifle_sg552", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_huntingrifle.mdl",
                    "materials/models/v_models/weapons/sniper/v_sniper_a.vtf",
                ],
                &["weapon:hunting_rifle", "content:model"],
            ),
            (
                &[
                    "models/v_models/v_sniper_military.mdl",
                    "models/w_models/weapons/w_snip_scout.mdl",
                    "models/w_models/weapons/w_snip_awp.mdl",
                ],
                &[
                    "weapon:sniper_military",
                    "weapon:sniper_scout",
                    "weapon:sniper_awp",
                    "content:model",
                ],
            ),
            (
                &[
                    "models/v_models/v_pistolA.mdl",
                    "sound/weapons/dual_pistol/deploy.wav",
                ],
                &["weapon:pistol", "content:model", "content:sound"],
            ),
            (
                &[
                    "models/v_models/v_desert_eagle.mdl",
                    "materials/vgui/hud/icon_deagle_s.vtf",
                ],
                &["weapon:pistol_magnum", "content:model"],
            ),
            (
                &[
                    "models/weapons/melee/v_cricket_bat.mdl",
                    "models/weapons/melee/v_bat.mdl",
                    "materials/models/weapons/melee/chainsaw.vtf",
                ],
                &[
                    "weapon:chainsaw",
                    "weapon:melee_bat",
                    "weapon:melee_cricket_bat",
                    "content:model",
                ],
            ),
            (
                &[
                    "models/v_models/v_molotov.mdl",
                    "models/w_models/weapons/w_eq_bile_flask.mdl",
                    "sound/weapons/ceda_jar/ceda_jar_explode.wav",
                ],
                &[
                    "item:molotov",
                    "item:bile_jar",
                    "content:model",
                    "content:sound",
                ],
            ),
            (
                &[
                    "materials/models/v_models/weapons/shotgun/shotgun_chrome.vtf",
                    "materials/models/v_models/weapons/shotgun/shotgun_chrome.vmt",
                ],
                &["weapon:chrome_shotgun", "content:texture"],
            ),
            (
                &[
                    "materials/models/weapons/v_models/smg_mp5/mp5.vtf",
                    "materials/models/weapons/w_models/w_snip_awp/awp.vtf",
                    "materials/models/v_models/weapons/eq_incendiary_ammopack/box.vtf",
                    "materials/models/weapons/melee/katana/blade.vtf",
                    "materials/models/weapons/melee/nightstick.vtf",
                ],
                &[
                    "weapon:smg_mp5",
                    "weapon:sniper_awp",
                    "weapon:melee_katana",
                    "weapon:melee_tonfa",
                    "item:ammo_upgrade",
                    "content:texture",
                ],
            ),
            (
                &[
                    "sound/player/items/adrenaline/adrenaline_cap_off.wav",
                    "sound/player/items/pain_pills/pills_use_1.wav",
                    "sound/player/survivor/heal/bandaging_1.wav",
                ],
                &[
                    "item:medkit",
                    "item:pain_pills",
                    "item:adrenaline",
                    "content:sound",
                ],
            ),
            (
                &[
                    "models/weapons/melee/v_katana.mdl",
                    "materials/vgui/hud/melee_katana.vtf",
                    "models/v_models/v_autoshotgun.mdl",
                    "materials/vgui/hud/auto_shotgun.vtf",
                ],
                &[
                    "weapon:auto_shotgun",
                    "weapon:melee_katana",
                    "content:model",
                ],
            ),
            (
                &[
                    "models/v_models/v_gascan.mdl",
                    "models/v_models/v_gnome.mdl",
                    "models/props/terror/incendiary_ammo.mdl",
                ],
                &[
                    "item:ammo_upgrade",
                    "item:gascan",
                    "item:gnome",
                    "content:model",
                ],
            ),
        ]);
    }

    #[test]
    fn detects_campaigns_maps_ui_and_misc_content_categories() {
        assert_cases(&[
            (
                &["materials/vgui/s_panel_producer.vtf"],
                &["survivor:rochelle", "content:ui"],
            ),
            (
                &[
                    "models/v_models/v_rifle.mdl",
                    "materials/vgui/s_panel_hand.vtf",
                ],
                &["weapon:rifle_m16", "content:model", "content:ui"],
            ),
            (
                &[
                    "materials/console/background01_widescreen.vtf",
                    "materials/sprites/scope_arc.vtf",
                ],
                &["content:ui"],
            ),
            (
                &[
                    "missions/chernobyl.txt",
                    "maps/l4d2_chernobyl_01.bsp",
                    "maps/l4d2_chernobyl_02.bsp",
                    "models/props_chernobyl/reactor.mdl",
                    "materials/chernobyl/wall.vtf",
                    "sound/chernobyl/geiger.wav",
                    "scripts/vscripts/chernobyl_finale.nut",
                ],
                &["content:campaign"],
            ),
            (&["maps/custom_arena.bsp"], &["content:map"]),
            (
                &[
                    "missions/custom_survival.txt",
                    "maps/custom_survival_arena.bsp",
                ],
                &["content:map"],
            ),
            (
                &["missions/campaign_patch.txt", "resource/valve_schinese.txt"],
                &["content:localization"],
            ),
            (&["resource/ui/l4d360ui_mainmenu.res"], &["content:ui"]),
            (
                &["modes/my_mutation.txt", "scripts/vscripts/my_mutation.nut"],
                &["content:vscript", "content:mutation"],
            ),
            (&["addoninfo.txt", "data/payload.bin"], &[]),
            (
                &[
                    r"Materials\Skybox\night_sky_bk.vtf",
                    r"Materials\Effects\Flashlight001.vtf",
                    r"Materials\Correction\cinematic.raw",
                    r"Resource\my_font.ttf",
                    r"Media\l4d2_background01.bik",
                ],
                &[
                    "content:skybox",
                    "content:color_correction",
                    "content:flashlight",
                    "content:video",
                    "content:font",
                ],
            ),
        ]);
    }
}
