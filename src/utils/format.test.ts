// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { AddonSummary } from '../api/ipc';
import * as fmt from './format';

const defaultRenameRules = {
  enableWorkshopIdPrefix: true,
  enableGroupPrefix: true,
  convertFullwidthToHalfwidth: true,
  replaceDots: true,
  cleanNonAscii: false,
  invalidCharReplace: 'underscore' as const,
  maxFilenameLength: 0,
  enableRemoveDoubleSpaces: true,
  measureUtf8PathLimit: true,
};

function makeSampleAddon(overrides: Partial<AddonSummary> = {}): AddonSummary {
  return {
    id: 'hash:sample',
    title: 'Sample Addon',
    installState: 'installed',
    primaryDir: 'loading',
    enabled: true,
    fileSize: 1024,
    filesCount: 1,
    categories: ['Campaign'],
    maps: [],
    hasDummyBypass: false,
    remoteStatus: 'unknown',
    updateAvailable: false,
    addonInfo: {},
    ...overrides,
  };
}

describe('format utilities', () => {
  it.each([
    [0, '0 B'],
    [512, '512 B'],
    [1024 * 1024 * 12.5, '12.5 MB'],
  ])('formats byte size %s as %s', (bytes, expected) => {
    expect(fmt.formatBytes(bytes)).toBe(expected);
  });

  it.each([
    [0, '0 B/s'],
    [-100, '0 B/s'],
    [Number.NaN, '0 B/s'],
    [1536, '1.5 KB/s'],
    [1024 * 1024 * 12.5, '12.5 MB/s'],
  ])('formats transfer speed %s as %s', (bps, expected) => {
    expect(fmt.formatSpeed(bps)).toBe(expected);
  });

  it('validates positive u64 workshop IDs from numbers, #ids, Steam HTTPS/schemeless URLs, and steam:// URIs', () => {
    const validCases: Array<[string, string]> = [
      ['2814104912', '2814104912'],
      ['#2814104912', '2814104912'],
      ['00042', '42'],
      ['#00042', '42'],
      ['https://steamcommunity.com/sharedfiles/filedetails/?id=3499001245', '3499001245'],
      ['steam://url/CommunityFilePage/2814104912', '2814104912'],
    ];
    for (const [input, expected] of validCases) expect(fmt.extractWorkshopIdInput(input)).toBe(expected);
    expect(fmt.extractWorkshopLinkId('steamcommunity.com/workshop/filedetails/?searchtext=coop&id=3499001245')).toBe('3499001245');

    for (const invalid of [
      'https://steamcommunity.com/groups/example?id=42',
      'https://example.test/steamcommunity.com/sharedfiles/filedetails/?id=42',
      'https://steamcommunity.com/sharedfiles/filedetails/?id=42extra',
      '0', '000', '#0', '18446744073709551616', 'not-a-valid-id',
    ]) {
      expect(fmt.extractWorkshopIdInput(invalid)).toBeNull();
    }
  });

  it('extracts file base names across Windows and POSIX paths', () => {
    expect(fmt.getFileBaseName('C:\\Games\\L4D2\\addons\\sample.vpk')).toBe('sample.vpk');
    expect(fmt.getFileBaseName('/steam/addons/workshop/12345.vpk')).toBe('12345.vpk');
  });

  it('switches cleanly across workshop_title, addon_title, and file_name preferences', () => {
    expect(fmt.stripVpkExtension('[12345] yama_part1.vpk.disabled')).toBe('[12345] yama_part1');
    const addon = makeSampleAddon({
      title: 'Yama Campaign Remastered',
      workshopTitle: 'Yama Campaign Remastered',
      addonTitle: 'Yama',
      currentFileName: '[3011942811] Yama_Campaign.vpk.disabled',
    });
    expect(fmt.formatAddonDisplayName(addon)).toBe('Yama Campaign Remastered');
    expect(fmt.formatAddonDisplayName(addon, 'workshop_title')).toBe('Yama Campaign Remastered');
    expect(fmt.formatAddonDisplayName(addon, 'addon_title')).toBe('Yama');
    expect(fmt.formatAddonDisplayName(addon, 'file_name')).toBe('[3011942811] Yama_Campaign');
    expect(fmt.resolveAddonMetadataTitle(addon, 'workshop_title')).toBe('Yama Campaign Remastered');
    expect(fmt.resolveAddonMetadataTitle(addon, 'addon_title')).toBe('Yama');
  });

  it('disambiguates multi-part bundle members with identical or generic addon titles', () => {
    const localParts = [1, 2].map((n) =>
      makeSampleAddon({ id: `hash:p${n}`, title: 'Silent Hill: Otherside', addonTitle: 'Silent Hill: Otherside', currentFileName: `silenthill_part${n}.vpk` }),
    );
    expect(fmt.formatBundleMemberLabel(localParts[0], localParts, 'addon_title', 'Silent Hill: Otherside')).toBe('Silent Hill: Otherside · silenthill_part1');
    expect(fmt.formatBundleMemberLabel(localParts[1], localParts, 'addon_title', 'Silent Hill: Otherside')).toBe('Silent Hill: Otherside · silenthill_part2');
    expect(fmt.formatBundleMemberLabel(localParts[0], localParts, 'file_name', 'Silent Hill: Otherside')).toBe('silenthill_part1');

    const mixedPart1 = makeSampleAddon({ id: 'hash:m1', title: 'Yama', addonTitle: 'Yama', currentFileName: 'yama_1.vpk' });
    const mixedPart2 = makeSampleAddon({ id: 'hash:m2', title: 'yama_2', currentFileName: 'yama_2.vpk' });
    expect(fmt.formatBundleMemberLabel(mixedPart1, [mixedPart1, mixedPart2], 'addon_title', 'Yama')).toBe('Yama · yama_1');

    const colliding = [101, 102].map((wid, idx) =>
      makeSampleAddon({ id: `ws:${wid}`, workshopId: String(wid), title: `Yama (Part ${idx + 1})`, workshopTitle: `Yama (Part ${idx + 1})`, currentFileName: 'shared_name.vpk' }),
    );
    expect(fmt.formatBundleMemberLabel(colliding[0], colliding, 'file_name', 'Yama')).toBe('shared_name · #101');
  });

  it('falls back to file stem when metadata titles are SDK placeholders and strips bracket prefixes', () => {
    const placeholderAddon = makeSampleAddon({
      title: 'My First Add-on', addonTitle: 'My First Add-on', addonInfo: { addontitle: 'My Add-on' },
      currentFileName: 'sakura_campaign_第1部分.vpk',
    });
    expect(fmt.resolveAddonMetadataTitle(placeholderAddon)).toBe('sakura_campaign_第1部分');
    expect(fmt.stripLeadingBracketPrefixes('[2814104912] [Campaigns] Chernobyl')).toBe('Chernobyl');
  });

  it('uses filenames when both metadata titles collide across bundle members', () => {
    const parts = ['north', 'south'].map((name) =>
      makeSampleAddon({
        id: `hash:${name}`, title: 'City Escape Campaign', workshopTitle: 'City Escape Campaign',
        addonTitle: 'City Escape', currentFileName: `${name}.vpk`,
      }),
    );
    expect(parts.map((p) => fmt.formatBundleMemberLabel(p, parts))).toEqual(['City Escape Campaign · north', 'City Escape Campaign · south']);
    expect(parts.map((p) => fmt.formatBundleMemberLabel(p, parts, 'addon_title'))).toEqual(['City Escape · north', 'City Escape · south']);

    parts[1].addonTitle = 'City Escape Part 2';
    expect(fmt.formatBundleMemberLabel(parts[1], parts)).toBe('City Escape Part 2');
  });

  it.each([
    ['underscore', '[2814104912] [Campaigns] Chernobyl_Chapter One(v2_4)_Part!.vpk'],
    ['space', '[2814104912] [Campaigns] Chernobyl_Chapter One(v2_4) Part!.vpk'],
    ['empty', '[2814104912] [Campaigns] Chernobyl_Chapter One(v2_4)Part!.vpk'],
  ] as const)('converts fullwidth, replaces dots, and cleans non-ASCII with %s replacement', (replacement, expected) => {
    const out = fmt.previewFilenameByRules(
      { ...defaultRenameRules, cleanNonAscii: true, invalidCharReplace: replacement },
      { workshopId: '2814104912', groupName: 'Campaigns', title: '  Chernobyl：Chapter  One（v2.4）中Part! ' },
    );
    expect(out).toBe(expected);
  });

  it('summarizes batch reports accurately', () => {
    expect(fmt.summarizeBatchReport({
      items: [
        { addonId: 'a', status: 'applied' },
        { addonId: 'b', status: 'unchanged' },
        { addonId: 'c', status: 'failed', error: { code: 'conflict', message: 'exists' } },
        { addonId: 'd', status: 'not_attempted' },
      ],
    })).toEqual({ applied: 1, unchanged: 1, failed: 1, notAttempted: 1, hasIssue: true });
  });

  it('matches addons directly by map ID, .bsp filename, console map command, #id, and Workshop URL', () => {
    const addon = makeSampleAddon({
      workshopId: '2814104912',
      title: 'Chernobyl: Chapter One',
      maps: [{ code: 'chernobyl01_docks', name: 'Pripyat Docks' }, { code: 'c99m2_reactor', name: 'Reactor Core' }],
    });

    for (const q of [
      'chernobyl01_docks', 'c99m2', 'c99m2_reactor.bsp', 'maps/c99m2_reactor.bsp', 'maps\\chernobyl01_docks.bsp',
      'map chernobyl01_docks', 'map c99', 'map "chernobyl01_docks" coop', 'changelevel c99m2_reactor.bsp',
      'changelevel2 c99m2_reactor', 'ss_map chernobyl01_docks versus', '#2814104912', '#0002814104912',
      '0002814104912', 'https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912',
    ]) {
      expect(fmt.matchesAddonSearch(addon, q)).toBe(true);
    }

    const packAddon = makeSampleAddon({ title: 'Urban Props', maps: [{ code: 'c99m2_pack', name: 'Storage Yard' }] });
    expect(fmt.matchesAddonSearch(packAddon, 'map pack')).toBe(false);
    expect(fmt.matchesAddonSearch(packAddon, 'map c99m2_pack')).toBe(true);

    expect(fmt.matchesAddonSearch(addon, 'c99m2_reactor', { redactTitle: true })).toBe(true);
    expect(fmt.matchesAddonSearch(addon, 'Reactor Core', { redactTitle: true })).toBe(false);
  });

  it('translates plain and parameterized backend i18n keys with safe fallback', () => {
    const mockT = (key: string, options?: Record<string, unknown>): string => {
      if (key === 'game.errors.unhookedStartupVpkLocked') return 'Locked startup VPK';
      if (key === 'game.errors.activeMapUnload') return `Cannot unload ${String(options?.title)} on ${String(options?.map)}`;
      return key;
    };
    expect(fmt.translateBackendMessage('game.errors.unhookedStartupVpkLocked', mockT)).toBe('Locked startup VPK');
    expect(fmt.translateBackendMessage('i18n:game.errors.activeMapUnload:{"title":"Chernobyl","map":"c1m1_hotel"}', mockT)).toBe('Cannot unload Chernobyl on c1m1_hotel');
    expect(fmt.translateBackendMessage('Internal I/O failure', mockT)).toBe('Internal I/O failure');
  });

  it('caps auto-renamed paths at 127 UTF-8 bytes and locks UTF-8 measurement on non-Windows', () => {
    const baseDir = '/home/player/.local/share/Steam/steamapps/common/Left 4 Dead 2/left4dead2/addons';
    const fileName = fmt.previewFilenameByRules(
      defaultRenameRules,
      { workshopId: '2814104912', groupName: 'Campaigns', title: '中文战役超长标题测试一二三四五六七八九十' },
      { baseDir },
    );
    expect(fileName.endsWith('.vpk')).toBe(true);
    expect(fmt.measureUtf8Bytes(`${baseDir}/${fileName}`)).toBeLessThanOrEqual(127);

    const tightDir = 'a'.repeat(119);
    expect(fmt.sanitizeVpkFilename('CON_very_long_addon.vpk', defaultRenameRules, { baseDir: tightDir })).toBe('_CO.vpk');

    expect(fmt.isWindowsHost('windows')).toBe(true);
    expect(fmt.isWindowsHost('linux')).toBe(false);
    expect(fmt.isWindowsHost('darwin')).toBe(false);
    expect(fmt.normalizeRenameRules({ ...defaultRenameRules, measureUtf8PathLimit: false }, 'linux').measureUtf8PathLimit).toBe(true);
    expect(fmt.normalizeRenameRules({ ...defaultRenameRules, measureUtf8PathLimit: false }, 'windows').measureUtf8PathLimit).toBe(false);
    expect(fmt.isValidMaxFilenameLength(0)).toBe(true);
    expect(fmt.isValidMaxFilenameLength(4)).toBe(false);
    expect(fmt.isValidMaxFilenameLength(9)).toBe(false);
    expect(fmt.isValidMaxFilenameLength(10)).toBe(true);

    const noDotsMax10 = { ...defaultRenameRules, replaceDots: false, maxFilenameLength: 10 };
    expect(fmt.sanitizeVpkFilename('...abcdefgh.vpk', noDotsMax10)).toBe('abcdef.vpk');
    const reservedMax10 = fmt.sanitizeVpkFilename('CON.12345.vpk', noDotsMax10);
    expect(reservedMax10).toBe('_CON.1.vpk');
    expect(fmt.sanitizeVpkFilename(reservedMax10, noDotsMax10)).toBe(reservedMax10);
  });
});
