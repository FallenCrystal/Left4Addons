use super::tags::Tag;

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

struct MeleeMaterialRule {
    tag: Tag,
    substrings: &'static [&'static str],
    tokens: &'static [&'static str],
}

const MELEE_MATERIAL_RULES: &[MeleeMaterialRule] = &[
    MeleeMaterialRule {
        tag: Tag::WeaponChainsaw,
        substrings: &["chainsaw"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeFireaxe,
        substrings: &["fireaxe"],
        tokens: &["axe"],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeKatana,
        substrings: &["katana"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeMachete,
        substrings: &["machete"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeCrowbar,
        substrings: &["crowbar"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeCricketBat,
        substrings: &["cricket"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeBat,
        substrings: &["baseball"],
        tokens: &["bat"],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeFryingPan,
        substrings: &["frying_pan"],
        tokens: &["pan"],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeGuitar,
        substrings: &["guitar"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeTonfa,
        substrings: &["tonfa", "nightstick"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeGolfclub,
        substrings: &["golf"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeKnife,
        substrings: &["knife"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleePitchfork,
        substrings: &["pitchfork"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeShovel,
        substrings: &["shovel"],
        tokens: &[],
    },
    MeleeMaterialRule {
        tag: Tag::WeaponMeleeRiotshield,
        substrings: &["riotshield", "shield"],
        tokens: &[],
    },
];

pub(super) fn normalize_vpk_path_into(raw: &str, out: &mut String) {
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

pub(super) fn dir_is_or_under(dir: &str, prefix: &str) -> bool {
    dir == prefix || (dir.starts_with(prefix) && dir.as_bytes().get(prefix.len()) == Some(&b'/'))
}

pub(super) fn strip_dir_prefix<'a>(dir: &'a str, prefix: &str) -> Option<&'a str> {
    if dir == prefix {
        Some("")
    } else {
        dir.strip_prefix(prefix)?.strip_prefix('/')
    }
}

pub(super) fn split_path_parts(norm: &str) -> (&str, &str, &str, &str) {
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

pub(super) fn exact_or_prefix(stem: &str, pat: &str) -> bool {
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

pub(super) fn match_weapon_or_item_key(key: &str, allow_prefix: bool) -> Option<Tag> {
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

pub(super) fn match_survivor_name(token: &str) -> Option<Tag> {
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

pub(super) fn match_survivor_in_stem(stem: &str) -> Option<Tag> {
    stem.split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(match_survivor_name)
}

pub(super) fn match_special_infected_token(token: &str) -> Option<Tag> {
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

pub(super) fn match_infected_stem(stem: &str) -> Option<Tag> {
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

pub(super) fn match_bacteria_stem(stem: &str) -> Option<Tag> {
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

pub(super) fn match_weapon_or_item_model(dir: &str, stem: &str) -> Option<Tag> {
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

pub(super) fn match_weapon_script(dir: &str, stem: &str) -> Option<Tag> {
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
    MELEE_MATERIAL_RULES.iter().find_map(|rule| {
        let matched = rule.substrings.iter().any(|s| text.contains(s))
            || rule.tokens.iter().any(|t| contains_token(text, t));
        matched.then_some(rule.tag)
    })
}

pub(super) fn match_weapon_material_path(rest_after_weapons: &str, stem: &str) -> Option<Tag> {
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

pub(super) fn match_vgui_weapon_icon(stem: &str) -> Option<Tag> {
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
