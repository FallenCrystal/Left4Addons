macro_rules! define_tags {
    ($(($variant:ident, $id:literal)),+ $(,)?) => {
        #[repr(u8)]
        #[derive(Copy, Clone, Debug, PartialEq, Eq)]
        pub(super) enum Tag {
            $($variant,)+
        }

        /// Canonical ordering of detected content tags:
        /// 1. Survivors (L4D2 then L4D1)
        /// 2. Special & Common Infected
        /// 3. Weapons (Shotguns -> SMGs -> Rifles -> Snipers -> Heavy -> Pistols -> Melees)
        /// 4. Items (Medical -> Throwables -> Upgrades -> Carryables)
        /// 5. Content / Asset types
        pub(super) const CANONICAL_TAG_ORDER: &[&str] = &[$($id,)+];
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
    pub(super) fn is_melee(self) -> bool {
        (self as u8) >= (Tag::WeaponMeleeFireaxe as u8)
            && (self as u8) <= (Tag::WeaponMeleeRiotshield as u8)
    }
}

const _: () = assert!(CANONICAL_TAG_ORDER.len() <= u128::BITS as usize);

#[derive(Default, Copy, Clone)]
pub(super) struct TagSet(pub(super) u128);

impl TagSet {
    #[inline]
    pub(super) fn insert(&mut self, tag: Tag) {
        self.0 |= 1u128 << (tag as u8);
    }

    #[inline]
    pub(super) fn retain_campaign_entities(self) -> Self {
        const ENTITY_MASK: u128 = (1u128 << (Tag::ItemMedkit as u8)) - 1;
        Self(self.0 & ENTITY_MASK)
    }

    pub(super) fn into_vec(self) -> Vec<String> {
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
