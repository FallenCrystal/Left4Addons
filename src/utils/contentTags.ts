import type { TFunction } from 'i18next';

export type ContentTagKind = 'survivor' | 'infected' | 'weapon' | 'item' | 'content' | 'other';

export type ContentTagTone = 'primary' | 'tertiary' | 'secondary' | 'surface';

const EXTRA_SEARCH_ALIASES: Record<string, readonly string[]> = {
  'survivor:nick': ['nick', 'gambler'],
  'survivor:rochelle': ['rochelle', 'producer'],
  'survivor:coach': ['coach'],
  'survivor:ellis': ['ellis', 'mechanic'],
  'survivor:bill': ['bill', 'namvet'],
  'survivor:zoey': ['zoey', 'teenangst', 'teengirl'],
  'survivor:louis': ['louis', 'manager'],
  'survivor:francis': ['francis', 'biker'],
  'infected:tank': ['tank', 'hulk', '坦克'],
  'infected:witch': ['witch', '女巫', '妹子'],
  'infected:hunter': ['hunter', '猎手'],
  'infected:smoker': ['smoker', '烟鬼', '舌头'],
  'infected:boomer': ['boomer', 'boomette', '胖子'],
  'infected:charger': ['charger', '牛'],
  'infected:jockey': ['jockey', '猴子'],
  'infected:spitter': ['spitter', '口水'],
  'infected:common': ['common', 'common infected', '普通感染者', '普感', '小丧尸'],
  'weapon:pump_shotgun': ['木喷', '单喷', '泵式', '泵式霰弹枪', 'pump', 'pump shotgun'],
  'weapon:chrome_shotgun': ['铁喷', '单喷', '铬式', '铬式霰弹枪', 'chrome', 'chrome shotgun'],
  'weapon:auto_shotgun': [
    '一代连喷',
    '连喷',
    'm1014',
    '自动霰弹枪',
    'tactical',
    'tactical shotgun',
    'auto shotgun',
  ],
  'weapon:combat_shotgun': [
    '二代连喷',
    '连喷',
    'spas',
    'spas12',
    '多功能霰弹枪',
    '战斗霰弹枪',
    'combat',
    'combat shotgun',
  ],
  'weapon:smg': ['机冲', '乌兹', 'uzi', '冲锋枪', 'smg'],
  'weapon:smg_silenced': ['微冲', 'mac10', '消音冲锋枪', 'silenced smg', 'smg silenced'],
  'weapon:smg_mp5': ['mp5', 'mp5 冲锋枪'],
  'weapon:rifle_m16': ['m16', 'm16a2', '突击步枪', 'assault rifle'],
  'weapon:rifle_ak47': ['ak', 'ak47', 'ak-47', '突击步枪'],
  'weapon:rifle_desert': ['三连发', 'scar', 'scar-l', '战斗步枪', 'combat rifle', 'desert rifle'],
  'weapon:rifle_sg552': ['sg552', '552', '突击步枪'],
  'weapon:rifle_m60': ['m60', '机枪'],
  'weapon:hunting_rifle': ['木狙', '猎枪', 'mini14', 'hunting rifle'],
  'weapon:sniper_military': ['连狙', '军狙', 'g3sg1', '军用狙击步枪', 'military sniper'],
  'weapon:sniper_scout': ['鸟狙', 'scout', '侦察狙击步枪'],
  'weapon:sniper_awp': ['大狙', 'awp', 'awp 狙击步枪'],
  'weapon:grenade_launcher': ['榴弹', '榴弹发射器', 'm79', 'grenade launcher'],
  'weapon:chainsaw': ['电锯', '链锯', 'chainsaw'],
  'weapon:pistol': ['小手枪', '手枪', '双枪', 'p220', 'pistol'],
  'weapon:pistol_magnum': ['沙鹰', '马格南', '马格南手枪', 'deagle', 'magnum', 'desert eagle'],
  'weapon:melee_fireaxe': ['消防斧', '斧头', 'fire axe', 'axe'],
  'weapon:melee_katana': ['武士刀', '太刀', 'katana'],
  'weapon:melee_machete': ['砍刀', '开山刀', 'machete'],
  'weapon:melee_crowbar': ['撬棍', '物理学圣剑', 'crowbar'],
  'weapon:melee_bat': ['棒球棍', '棒球棒', 'baseball bat', 'bat'],
  'weapon:melee_cricket_bat': ['板球拍', '板球棒', 'cricket bat'],
  'weapon:melee_frying_pan': ['平底锅', '煎锅', 'frying pan', 'pan'],
  'weapon:melee_guitar': ['吉他', '电吉他', 'electric guitar', 'guitar'],
  'weapon:melee_tonfa': ['警棍', '拐棍', 'tonfa', 'nightstick'],
  'weapon:melee_golfclub': ['高尔夫球杆', '高尔夫', 'golf club'],
  'weapon:melee_knife': ['小刀', '匕首', 'knife'],
  'weapon:melee_pitchfork': ['草叉', '干草叉', 'pitchfork'],
  'weapon:melee_shovel': ['铁铲', '铲子', 'shovel'],
  'weapon:melee_riotshield': ['防暴盾', '防爆盾', '防暴盾牌', 'riot shield'],
  'item:medkit': ['医疗包', '急救包', 'medkit', 'first aid kit'],
  'item:defibrillator': ['电击器', '除颤器', 'defib', 'defibrillator'],
  'item:pain_pills': ['止痛药', '药丸', 'pills', 'pain pills'],
  'item:adrenaline': ['肾上腺素', '针', 'adrenaline'],
  'item:molotov': ['火瓶', '燃烧瓶', 'molotov'],
  'item:pipe_bomb': ['土雷', '土制炸弹', 'pipe bomb'],
  'item:bile_jar': ['胆汁', '胆汁炸弹', 'bile', 'vomitjar'],
  'item:ammo_upgrade': ['弹药包', '升级弹药包', '燃烧弹', '高爆弹', 'ammo upgrade'],
  'item:gascan': ['油桶', '汽油桶', 'gascan', 'gas can'],
  'item:gnome': ['侏儒', '花园地精', 'gnome'],
  'item:cola': ['可乐', '可乐瓶', 'cola'],
  'content:campaign': ['战役', 'campaign'],
  'content:map': ['地图', 'map'],
  'content:model': ['模型', 'model'],
  'content:sound': ['声音包', '音效', '语音', 'sound', 'sound pack', 'audio'],
  'content:music': ['音乐', 'bgm', 'music'],
  'content:texture': ['贴图', '皮肤', '材质', 'texture', 'skin'],
  'content:animation': ['动画', '动作', 'animation'],
  'content:vscript': ['vscript', '脚本'],
  'content:mutation': ['突变', '突变模式', 'mutation'],
  'content:script': ['脚本', 'script'],
  'content:ui': ['界面', 'hud', 'ui', '准星'],
  'content:particle': ['特效', '粒子', 'particle', 'effects'],
  'content:skybox': ['天空盒', 'skybox'],
  'content:color_correction': ['调色', '滤镜', 'color correction'],
  'content:flashlight': ['手电筒', 'flashlight'],
  'content:video': ['背景视频', 'video', 'menu video'],
  'content:font': ['字体', 'font'],
  'content:localization': ['字幕', '文本', '汉化', 'localization', 'captions'],
  'content:decal': ['涂鸦', '贴花', 'decal'],
  'content:prop': ['场景道具', '道具', 'prop', 'props'],
};

const TAG_ORDER_INDEX = new Map<string, number>(
  Object.keys(EXTRA_SEARCH_ALIASES).map((tag, index) => [tag, index]),
);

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
  const { kind, key } = parseContentTag(tag);
  if (kind === 'weapon') {
    const branch = useIdiomaticWeaponNames ? 'weaponIdiomatic' : 'weaponLiteral';
    return t(`contentTags.${branch}.${key}`, {
      defaultValue: t(`contentTags.weaponLiteral.${key}`, { defaultValue: key }),
    });
  }
  if (kind === 'item') {
    const branch = useIdiomaticWeaponNames ? 'itemIdiomatic' : 'itemLiteral';
    return t(`contentTags.${branch}.${key}`, {
      defaultValue: t(`contentTags.itemLiteral.${key}`, { defaultValue: key }),
    });
  }
  if (kind === 'survivor' || kind === 'infected' || kind === 'content') {
    return t(`contentTags.${kind}.${key}`, { defaultValue: key });
  }
  return key;
}

export function getContentTagSearchTokens(tag: string): readonly string[] {
  const known = EXTRA_SEARCH_ALIASES[tag];
  if (known) return known;
  const { key } = parseContentTag(tag);
  return [key.toLowerCase()];
}

export function matchesContentTagSearch(tags: readonly string[] | undefined, queryLower: string): boolean {
  if (!tags || tags.length === 0) return false;
  const includeNamespace = queryLower.includes(':');
  for (const tag of tags) {
    if (includeNamespace && tag.toLowerCase().includes(queryLower)) return true;
    const { key } = parseContentTag(tag);
    if (key.toLowerCase().includes(queryLower)) return true;
    const aliases = getContentTagSearchTokens(tag);
    if (aliases.some((alias) => alias.toLowerCase().includes(queryLower))) {
      return true;
    }
  }
  return false;
}
