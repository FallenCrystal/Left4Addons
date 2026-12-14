import { describe, expect, it } from 'vitest';
import i18n, { setAppLanguage } from '../i18n';
import { en } from '../i18n/en';
import { zh } from '../i18n/zh';
import {
  CANONICAL_CONTENT_TAGS,
  ZH_IDIOMATIC_LABELS,
  compareContentTags,
  formatContentTag,
  getContentTagTone,
  isEntityContentTag,
  matchesContentTagSearch,
  parseContentTag,
} from './contentTags';

describe('contentTags formatting and search', () => {
  it('keeps L4D1/L4D2 survivors and special infected names in English across zh and en', () => {
    const englishEntities: Array<[string, string]> = [
      ['survivor:nick', 'Nick'],
      ['survivor:rochelle', 'Rochelle'],
      ['survivor:coach', 'Coach'],
      ['survivor:ellis', 'Ellis'],
      ['survivor:bill', 'Bill'],
      ['survivor:zoey', 'Zoey'],
      ['survivor:louis', 'Louis'],
      ['survivor:francis', 'Francis'],
      ['infected:tank', 'Tank'],
      ['infected:witch', 'Witch'],
      ['infected:hunter', 'Hunter'],
      ['infected:smoker', 'Smoker'],
      ['infected:boomer', 'Boomer'],
      ['infected:charger', 'Charger'],
      ['infected:jockey', 'Jockey'],
      ['infected:spitter', 'Spitter'],
    ];

    for (const lang of ['zh', 'en'] as const) {
      setAppLanguage(lang);
      const t = i18n.getFixedT(lang);
      for (const [tag, expected] of englishEntities) {
        expect(formatContentTag(tag, t, true)).toBe(expected);
        expect(formatContentTag(tag, t, false)).toBe(expected);
      }
    }

    const tZh = i18n.getFixedT('zh');
    expect(formatContentTag('content:model', tZh, true)).toBe('模型');
    expect(formatContentTag('content:sound', tZh, true)).toBe('声音包');
    expect(formatContentTag('content:vscript', tZh, true)).toBe('VScript');
  });

  it('switches Chinese weapon and item labels between idiomatic nicknames and literal translations', () => {
    const tZh = i18n.getFixedT('zh');

    const pairs: Array<[string, string, string]> = [
      ['weapon:pump_shotgun', '木喷', '泵式霰弹枪'],
      ['weapon:chrome_shotgun', '铁喷', '铬式霰弹枪'],
      ['weapon:auto_shotgun', '一代连喷', '自动霰弹枪'],
      ['weapon:combat_shotgun', '二代连喷', '多功能霰弹枪'],
      ['weapon:smg', '机冲', '冲锋枪'],
      ['weapon:smg_silenced', '微冲', '消音冲锋枪'],
      ['weapon:rifle_desert', '三连发', '战斗步枪'],
      ['weapon:hunting_rifle', '木狙', '猎枪'],
      ['weapon:sniper_military', '连狙', '军用狙击步枪'],
      ['weapon:sniper_scout', '鸟狙', '侦察狙击步枪'],
      ['weapon:sniper_awp', '大狙', 'AWP 狙击步枪'],
      ['weapon:pistol_magnum', '沙鹰', '马格南手枪'],
      ['weapon:melee_katana', '武士刀', '武士刀'],
      ['weapon:melee_riotshield', '防暴盾', '防暴盾牌'],
      ['item:molotov', '火瓶', '燃烧瓶'],
      ['item:pipe_bomb', '土雷', '土制炸弹'],
      ['item:bile_jar', '胆汁', '胆汁炸弹'],
    ];

    for (const [tag, idiomatic, literal] of pairs) {
      expect(formatContentTag(tag, tZh, true)).toBe(idiomatic);
      expect(formatContentTag(tag, tZh, false)).toBe(literal);
    }

    const tEn = i18n.getFixedT('en');
    expect(formatContentTag('weapon:pump_shotgun', tEn, true)).toBe('Pump Shotgun');
    expect(formatContentTag('weapon:pump_shotgun', tEn, false)).toBe('Pump Shotgun');
    expect(formatContentTag('weapon:smg_silenced', tEn, true)).toBe('Silenced SMG');
  });

  it('matches every rendered en/zh tag label plus slang aliases without namespace over-matching', () => {
    const tags = ['survivor:rochelle', 'weapon:pump_shotgun', 'weapon:smg_silenced', 'content:sound'];

    expect(matchesContentTagSearch(tags, 'rochelle')).toBe(true);
    expect(matchesContentTagSearch(tags, '木喷')).toBe(true);
    expect(matchesContentTagSearch(tags, '泵式')).toBe(true);
    expect(matchesContentTagSearch(tags, '微冲')).toBe(true);
    expect(matchesContentTagSearch(tags, '消音冲锋枪')).toBe(true);
    expect(matchesContentTagSearch(tags, 'silenced smg')).toBe(true);
    expect(matchesContentTagSearch(tags, '声音包')).toBe(true);
    expect(matchesContentTagSearch(tags, 'weapon:pump')).toBe(true);
    expect(matchesContentTagSearch(tags, 'con')).toBe(false);
    expect(matchesContentTagSearch(tags, 'we')).toBe(false);
    expect(matchesContentTagSearch(['infected:tank'], 'in')).toBe(false);
    expect(matchesContentTagSearch(['item:cola'], 'it')).toBe(false);
    expect(matchesContentTagSearch(tags, 'tank')).toBe(false);
    expect(matchesContentTagSearch([], '木喷')).toBe(false);
    expect(matchesContentTagSearch(undefined, '木喷')).toBe(false);

    // Every rendered label across all 82 canonical tags in en and zh (idiomatic & literal) must match itself
    expect(CANONICAL_CONTENT_TAGS.length).toBe(82);
    for (const lang of ['en', 'zh'] as const) {
      const t = i18n.getFixedT(lang);
      for (const idiomatic of [true, false]) {
        for (const tag of CANONICAL_CONTENT_TAGS) {
          const rendered = formatContentTag(tag, t, idiomatic).toLowerCase();
          expect(matchesContentTagSearch([tag], rendered)).toBe(true);
        }
      }
    }
  });

  it('parses namespaces, entity classification, canonical sorting, tones, and keeps zh/en dictionaries aligned', () => {
    expect(parseContentTag('survivor:zoey')).toEqual({ kind: 'survivor', key: 'zoey' });
    expect(parseContentTag('weapon:pump_shotgun')).toEqual({ kind: 'weapon', key: 'pump_shotgun' });
    expect(parseContentTag('custom_tag')).toEqual({ kind: 'other', key: 'custom_tag' });

    expect(isEntityContentTag('survivor:bill')).toBe(true);
    expect(isEntityContentTag('infected:witch')).toBe(true);
    expect(isEntityContentTag('weapon:rifle_ak47')).toBe(true);
    expect(isEntityContentTag('item:medkit')).toBe(true);
    expect(isEntityContentTag('content:vscript')).toBe(false);

    expect(
      ['content:sound', 'content:campaign', 'weapon:pump_shotgun', 'survivor:rochelle'].sort(
        compareContentTags,
      ),
    ).toEqual(['survivor:rochelle', 'weapon:pump_shotgun', 'content:campaign', 'content:sound']);

    expect(getContentTagTone('survivor:nick')).toBe('primary');
    expect(getContentTagTone('weapon:rifle_m16')).toBe('primary');
    expect(getContentTagTone('infected:tank')).toBe('tertiary');
    expect(getContentTagTone('item:adrenaline')).toBe('tertiary');
    expect(getContentTagTone('content:music')).toBe('secondary');
    expect(getContentTagTone('custom_tag')).toBe('surface');

    for (const section of ['infected', 'weapon', 'item', 'content'] as const) {
      expect(Object.keys(zh.contentTags[section]).sort()).toEqual(
        Object.keys(en.contentTags[section]).sort(),
      );
    }
    for (const tag of Object.keys(ZH_IDIOMATIC_LABELS)) {
      expect(CANONICAL_CONTENT_TAGS.includes(tag)).toBe(true);
    }
  });
});
