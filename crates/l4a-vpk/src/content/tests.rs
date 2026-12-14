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
