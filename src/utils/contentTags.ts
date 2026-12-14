import type { TFunction } from 'i18next';
import { en } from '../i18n/en';
import { zh } from '../i18n/zh';

export type ContentTagKind = 'survivor' | 'infected' | 'weapon' | 'item' | 'content' | 'other';

export type ContentTagTone = 'primary' | 'tertiary' | 'secondary' | 'surface';

export const INVARIANT_ENTITY_LABELS: Readonly<Record<string, string>> = {
  'survivor:nick': 'Nick',
  'survivor:rochelle': 'Rochelle',
  'survivor:coach': 'Coach',
  'survivor:ellis': 'Ellis',
  'survivor:bill': 'Bill',
  'survivor:zoey': 'Zoey',
  'survivor:louis': 'Louis',
  'survivor:francis': 'Francis',
  'infected:tank': 'Tank',
  'infected:witch': 'Witch',
  'infected:hunter': 'Hunter',
  'infected:smoker': 'Smoker',
  'infected:boomer': 'Boomer',
  'infected:charger': 'Charger',
  'infected:jockey': 'Jockey',
  'infected:spitter': 'Spitter',
};

// Chinese community idiomatic nicknames for weapons and items whose colloquial name differs from the literal label.
export const ZH_IDIOMATIC_LABELS: Readonly<Record<string, string>> = {
  'weapon:pump_shotgun': '木喷',
  'weapon:chrome_shotgun': '铁喷',
  'weapon:auto_shotgun': '一代连喷',
  'weapon:combat_shotgun': '二代连喷',
  'weapon:smg': '机冲',
  'weapon:smg_silenced': '微冲',
  'weapon:smg_mp5': 'MP5',
  'weapon:rifle_m16': 'M16',
  'weapon:rifle_ak47': 'AK47',
  'weapon:rifle_desert': '三连发',
  'weapon:rifle_sg552': 'SG552',
  'weapon:rifle_m60': 'M60',
  'weapon:hunting_rifle': '木狙',
  'weapon:sniper_military': '连狙',
  'weapon:sniper_scout': '鸟狙',
  'weapon:sniper_awp': '大狙',
  'weapon:grenade_launcher': '榴弹',
  'weapon:chainsaw': '电锯',
  'weapon:pistol': '小手枪',
  'weapon:pistol_magnum': '沙鹰',
  'weapon:melee_machete': '砍刀',
  'weapon:melee_bat': '棒球棍',
  'weapon:melee_cricket_bat': '板球拍',
  'weapon:melee_frying_pan': '平底锅',
  'weapon:melee_guitar': '吉他',
  'weapon:melee_tonfa': '警棍',
  'weapon:melee_knife': '小刀',
  'weapon:melee_pitchfork': '草叉',
  'weapon:melee_shovel': '铁铲',
  'weapon:melee_riotshield': '防暴盾',
  'item:medkit': '医疗包',
  'item:defibrillator': '电击器',
  'item:molotov': '火瓶',
  'item:pipe_bomb': '土雷',
  'item:bile_jar': '胆汁',
  'item:ammo_upgrade': '弹药包',
  'item:gascan': '油桶',
  'item:gnome': '侏儒',
  'item:cola': '可乐',
};

// Extra internal codenames and community slang not already covered by en/zh UI labels.
const EXTRA_SLANG_ALIASES: Record<string, readonly string[]> = {
  'survivor:nick': ['gambler'],
  'survivor:rochelle': ['producer'],
  'survivor:ellis': ['mechanic'],
  'survivor:bill': ['namvet'],
  'survivor:zoey': ['teenangst', 'teengirl'],
  'survivor:louis': ['manager'],
  'survivor:francis': ['biker'],
  'infected:tank': ['hulk', '坦克'],
  'infected:witch': ['女巫', '妹子'],
  'infected:hunter': ['猎手'],
  'infected:smoker': ['烟鬼', '舌头'],
  'infected:boomer': ['boomette', '胖子'],
  'infected:charger': ['牛'],
  'infected:jockey': ['猴子'],
  'infected:spitter': ['口水'],
  'infected:common': ['普感', '小丧尸'],
  'weapon:pump_shotgun': ['单喷'],
  'weapon:chrome_shotgun': ['单喷'],
  'weapon:auto_shotgun': ['连喷', 'm1014', 'auto shotgun'],
  'weapon:combat_shotgun': ['连喷', 'spas', 'spas12', '战斗霰弹枪'],
  'weapon:smg': ['乌兹', 'uzi'],
  'weapon:smg_silenced': ['mac10', 'smg silenced'],
  'weapon:rifle_m16': ['m16a2', 'assault rifle'],
  'weapon:rifle_ak47': ['ak', 'ak47'],
  'weapon:rifle_desert': ['scar', 'scar-l', 'desert rifle'],
  'weapon:rifle_sg552': ['552'],
  'weapon:hunting_rifle': ['mini14'],
  'weapon:sniper_military': ['军狙', 'g3sg1'],
  'weapon:grenade_launcher': ['m79'],
  'weapon:pistol': ['双枪', 'p220'],
  'weapon:pistol_magnum': ['deagle', 'desert eagle'],
  'weapon:melee_fireaxe': ['斧头', 'axe'],
  'weapon:melee_katana': ['太刀'],
  'weapon:melee_crowbar': ['物理学圣剑'],
  'weapon:melee_tonfa': ['tonfa'],
  'weapon:melee_golfclub': ['高尔夫'],
  'weapon:melee_riotshield': ['防爆盾'],
  'item:medkit': ['medkit'],
  'item:defibrillator': ['defib'],
  'item:pain_pills': ['药丸', 'pills'],
  'item:adrenaline': ['针'],
  'item:bile_jar': ['vomitjar'],
  'item:ammo_upgrade': ['燃烧弹', '高爆弹'],
  'item:gascan': ['gascan'],
  'content:sound': ['音效', '语音', 'audio'],
  'content:music': ['bgm'],
  'content:texture': ['皮肤', '材质', 'skin'],
  'content:animation': ['动作'],
  'content:ui': ['准星'],
  'content:particle': ['粒子', 'particle'],
  'content:color_correction': ['滤镜'],
  'content:localization': ['汉化', 'localization'],
};

export const CANONICAL_CONTENT_TAGS: readonly string[] = [
  ...Object.keys(INVARIANT_ENTITY_LABELS),
  'infected:common',
  ...Object.keys(en.contentTags.weapon).map((k) => `weapon:${k}`),
  ...Object.keys(en.contentTags.item).map((k) => `item:${k}`),
  ...Object.keys(en.contentTags.content).map((k) => `content:${k}`),
];

const TAG_ORDER_INDEX = new Map<string, number>(
  CANONICAL_CONTENT_TAGS.map((tag, index) => [tag, index]),
);

const SEARCH_TOKENS_BY_TAG: ReadonlyMap<string, readonly string[]> = (() => {
  const map = new Map<string, readonly string[]>();

  for (const tag of CANONICAL_CONTENT_TAGS) {
    const tokens = new Set<string>();
    const add = (value: string | undefined) => {
      const lower = value?.trim().toLowerCase();
      if (lower) tokens.add(lower);
    };
    const { kind, key } = parseContentTag(tag);
    add(key);
    add(INVARIANT_ENTITY_LABELS[tag]);
    add(ZH_IDIOMATIC_LABELS[tag]);
    if (kind === 'infected' && key === 'common') {
      add(en.contentTags.infected.common);
      add(zh.contentTags.infected.common);
    } else if (kind === 'weapon') {
      add((en.contentTags.weapon as Record<string, string | undefined>)[key]);
      add((zh.contentTags.weapon as Record<string, string | undefined>)[key]);
    } else if (kind === 'item') {
      add((en.contentTags.item as Record<string, string | undefined>)[key]);
      add((zh.contentTags.item as Record<string, string | undefined>)[key]);
    } else if (kind === 'content') {
      add((en.contentTags.content as Record<string, string | undefined>)[key]);
      add((zh.contentTags.content as Record<string, string | undefined>)[key]);
    }
    for (const alias of EXTRA_SLANG_ALIASES[tag] ?? []) {
      add(alias);
    }
    map.set(tag, Array.from(tokens));
  }
  return map;
})();

export function parseContentTag(tag: string): { kind: ContentTagKind; key: string } {
  const idx = tag.indexOf(':');
  if (idx <= 0) {
    return { kind: 'other', key: tag };
  }
  const ns = tag.slice(0, idx);
  const key = tag.slice(idx + 1);
  if (
    ns === 'survivor' ||
    ns === 'infected' ||
    ns === 'weapon' ||
    ns === 'item' ||
    ns === 'content'
  ) {
    return { kind: ns, key };
  }
  return { kind: 'other', key: tag };
}

export function isEntityContentTag(tag: string): boolean {
  const { kind } = parseContentTag(tag);
  return kind === 'survivor' || kind === 'infected' || kind === 'weapon' || kind === 'item';
}

export function compareContentTags(a: string, b: string): number {
  const rankA = TAG_ORDER_INDEX.get(a);
  const rankB = TAG_ORDER_INDEX.get(b);
  if (rankA !== undefined && rankB !== undefined) return rankA - rankB;
  if (rankA !== undefined) return -1;
  if (rankB !== undefined) return 1;
  const entityDiff = Number(isEntityContentTag(b)) - Number(isEntityContentTag(a));
  if (entityDiff !== 0) return entityDiff;
  return a.localeCompare(b);
}

export function getContentTagTone(tag: string): ContentTagTone {
  const { kind } = parseContentTag(tag);
  switch (kind) {
    case 'survivor':
    case 'weapon':
      return 'primary';
    case 'infected':
    case 'item':
      return 'tertiary';
    case 'content':
      return 'secondary';
    default:
      return 'surface';
  }
}

export function formatContentTag(
  tag: string,
  t: TFunction,
  useIdiomaticWeaponNames: boolean = true,
): string {
  const invariant = INVARIANT_ENTITY_LABELS[tag];
  if (invariant) return invariant;
  const { kind, key } = parseContentTag(tag);
  if (kind === 'weapon' || kind === 'item') {
    if (useIdiomaticWeaponNames && t('contentTags.infected.common') === zh.contentTags.infected.common) {
      const idiomatic = ZH_IDIOMATIC_LABELS[tag];
      if (idiomatic) return idiomatic;
    }
    return t(`contentTags.${kind}.${key}`, { defaultValue: key });
  }
  if (kind === 'infected' || kind === 'content') {
    return t(`contentTags.${kind}.${key}`, { defaultValue: key });
  }
  return key;
}

export function getContentTagSearchTokens(tag: string): readonly string[] {
  const known = SEARCH_TOKENS_BY_TAG.get(tag);
  if (known) return known;
  return [parseContentTag(tag).key.toLowerCase()];
}

export function matchesContentTagSearch(
  tags: readonly string[] | undefined,
  queryLower: string,
): boolean {
  if (!tags || tags.length === 0) return false;
  const includeNamespace = queryLower.includes(':');
  for (const tag of tags) {
    if (includeNamespace && tag.toLowerCase().includes(queryLower)) return true;
    const tokens = getContentTagSearchTokens(tag);
    if (tokens.some((token) => token.includes(queryLower))) {
      return true;
    }
  }
  return false;
}
