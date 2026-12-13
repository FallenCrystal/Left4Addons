// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { AddonSummary } from '../api/ipc';
import {
  extractWorkshopIdInput,
  extractWorkshopLinkId,
  formatAddonDisplayName,
  formatBundleMemberLabel,
  formatBytes,
  formatSpeed,
  getFileBaseName,
  isValidMaxFilenameLength,
  isWindowsHost,
  matchesAddonSearch,
  measureUtf8Bytes,
  normalizeRenameRules,
  previewFilenameByRules,
  resolveAddonMetadataTitle,
  sanitizeVpkFilename,
  stripLeadingBracketPrefixes,
  stripVpkExtension,
  summarizeBatchReport,
  translateBackendMessage,
} from './format';

function makeSampleAddon(overrides: Partial<AddonSummary>): AddonSummary {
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
  it('formats byte sizes cleanly', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1024 * 1024 * 12.5)).toBe('12.5 MB');
  });

  it('formats transfer speeds including explicit 0 B/s', () => {
    expect(formatSpeed(0)).toBe('0 B/s');
    expect(formatSpeed(-100)).toBe('0 B/s');
    expect(formatSpeed(Number.NaN)).toBe('0 B/s');
    expect(formatSpeed(1536)).toBe('1.5 KB/s');
    expect(formatSpeed(1024 * 1024 * 12.5)).toBe('12.5 MB/s');
  });

  it('validates positive u64 workshop IDs from numbers, #ids, Steam HTTPS/schemeless URLs, and steam:// URIs', () => {
    expect(extractWorkshopIdInput('2814104912')).toBe('2814104912');
    expect(extractWorkshopIdInput('#2814104912')).toBe('2814104912');
    expect(extractWorkshopIdInput('00042')).toBe('42');
    expect(extractWorkshopIdInput('#00042')).toBe('42');
    expect(
      extractWorkshopIdInput('https://steamcommunity.com/sharedfiles/filedetails/?id=3499001245'),
    ).toBe('3499001245');
    expect(
      extractWorkshopLinkId('steamcommunity.com/workshop/filedetails/?searchtext=coop&id=3499001245'),
    ).toBe('3499001245');
    expect(extractWorkshopIdInput('steam://url/CommunityFilePage/2814104912')).toBe('2814104912');
    expect(extractWorkshopIdInput('https://steamcommunity.com/groups/example?id=42')).toBeNull();
    expect(
      extractWorkshopIdInput('https://example.test/steamcommunity.com/sharedfiles/filedetails/?id=42'),
    ).toBeNull();
    expect(
      extractWorkshopIdInput('https://steamcommunity.com/sharedfiles/filedetails/?id=42extra'),
    ).toBeNull();
    expect(extractWorkshopIdInput('0')).toBeNull();
    expect(extractWorkshopIdInput('000')).toBeNull();
    expect(extractWorkshopIdInput('#0')).toBeNull();
    expect(extractWorkshopIdInput('18446744073709551616')).toBeNull();
    expect(extractWorkshopIdInput('not-a-valid-id')).toBeNull();
  });

  it('extracts file base names across Windows and POSIX paths', () => {
    expect(getFileBaseName('C:\\Games\\L4D2\\addons\\sample.vpk')).toBe('sample.vpk');
    expect(getFileBaseName('/steam/addons/workshop/12345.vpk')).toBe('12345.vpk');
  });

  it('switches cleanly across workshop_title, addon_title, and file_name preferences', () => {
    expect(stripVpkExtension('[12345] yama_part1.vpk.disabled')).toBe('[12345] yama_part1');
    const addon = makeSampleAddon({
      title: 'Yama Campaign Remastered',
      workshopTitle: 'Yama Campaign Remastered',
      addonTitle: 'Yama',
      currentFileName: '[3011942811] Yama_Campaign.vpk.disabled',
    });
    expect(formatAddonDisplayName(addon)).toBe('Yama Campaign Remastered');
    expect(formatAddonDisplayName(addon, 'workshop_title')).toBe('Yama Campaign Remastered');
    expect(formatAddonDisplayName(addon, 'addon_title')).toBe('Yama');
    expect(formatAddonDisplayName(addon, 'file_name')).toBe('[3011942811] Yama_Campaign');
    expect(resolveAddonMetadataTitle(addon, 'workshop_title')).toBe('Yama Campaign Remastered');
    expect(resolveAddonMetadataTitle(addon, 'addon_title')).toBe('Yama');
  });

  it('disambiguates multi-part bundle members with identical or generic addon titles', () => {
    const localPart1 = makeSampleAddon({
      id: 'hash:p1',
      title: 'Silent Hill: Otherside',
      addonTitle: 'Silent Hill: Otherside',
      currentFileName: 'silenthill_part1.vpk',
    });
    const localPart2 = makeSampleAddon({
      id: 'hash:p2',
      title: 'Silent Hill: Otherside',
      addonTitle: 'Silent Hill: Otherside',
      currentFileName: 'silenthill_part2.vpk',
    });
    const siblings = [localPart1, localPart2];
    expect(
      formatBundleMemberLabel(localPart1, siblings, 'addon_title', 'Silent Hill: Otherside'),
    ).toBe('Silent Hill: Otherside · silenthill_part1');
    expect(
      formatBundleMemberLabel(localPart2, siblings, 'addon_title', 'Silent Hill: Otherside'),
    ).toBe('Silent Hill: Otherside · silenthill_part2');
    expect(
      formatBundleMemberLabel(localPart1, siblings, 'file_name', 'Silent Hill: Otherside'),
    ).toBe('silenthill_part1');

    // Also disambiguates when Part 1 has generic addonTitle == bundleName while Part 2 fell back to filename
    const mixedPart1 = makeSampleAddon({
      id: 'hash:m1',
      title: 'Yama',
      addonTitle: 'Yama',
      currentFileName: 'yama_1.vpk',
    });
    const mixedPart2 = makeSampleAddon({
      id: 'hash:m2',
      title: 'yama_2',
      currentFileName: 'yama_2.vpk',
    });
    expect(
      formatBundleMemberLabel(mixedPart1, [mixedPart1, mixedPart2], 'addon_title', 'Yama'),
    ).toBe('Yama · yama_1');

    // Under file_name preference, colliding filenames never leak workshopTitle
    const collidingFileA = makeSampleAddon({
      id: 'ws:101',
      workshopId: '101',
      title: 'Yama (Part 1)',
      workshopTitle: 'Yama (Part 1)',
      currentFileName: 'shared_name.vpk',
    });
    const collidingFileB = makeSampleAddon({
      id: 'ws:102',
      workshopId: '102',
      title: 'Yama (Part 2)',
      workshopTitle: 'Yama (Part 2)',
      currentFileName: 'shared_name.vpk',
    });
    expect(
      formatBundleMemberLabel(
        collidingFileA,
        [collidingFileA, collidingFileB],
        'file_name',
        'Yama',
      ),
    ).toBe('shared_name · #101');
  });

  it('falls back to file stem when metadata titles are SDK placeholders and strips bracket prefixes', () => {
    const placeholderAddon = makeSampleAddon({
      title: 'My First Add-on',
      addonTitle: 'My First Add-on',
      addonInfo: { addontitle: 'My Add-on' },
      currentFileName: 'sakura_campaign_第1部分.vpk',
    });
    expect(resolveAddonMetadataTitle(placeholderAddon)).toBe('sakura_campaign_第1部分');
    expect(stripLeadingBracketPrefixes('[2814104912] [Campaigns] Chernobyl')).toBe('Chernobyl');
  });

  it('uses filenames when both metadata titles collide across bundle members', () => {
    const parts = ['north', 'south'].map((name) =>
      makeSampleAddon({
        id: `hash:${name}`,
        title: 'City Escape Campaign',
        workshopTitle: 'City Escape Campaign',
        addonTitle: 'City Escape',
        currentFileName: `${name}.vpk`,
      }),
    );
    expect(parts.map((part) => formatBundleMemberLabel(part, parts))).toEqual([
      'City Escape Campaign · north',
      'City Escape Campaign · south',
    ]);
    expect(parts.map((part) => formatBundleMemberLabel(part, parts, 'addon_title'))).toEqual([
      'City Escape · north',
      'City Escape · south',
    ]);

    parts[1].addonTitle = 'City Escape Part 2';
    expect(formatBundleMemberLabel(parts[1], parts)).toBe('City Escape Part 2');
  });

  it.each([
    ['underscore', '[2814104912] [Campaigns] Chernobyl_Chapter One(v2_4)_Part!.vpk'],
    ['space', '[2814104912] [Campaigns] Chernobyl_Chapter One(v2_4) Part!.vpk'],
    ['empty', '[2814104912] [Campaigns] Chernobyl_Chapter One(v2_4)Part!.vpk'],
  ] as const)('converts fullwidth, replaces dots, and cleans non-ASCII with %s replacement', (replacement, expected) => {
    const out = previewFilenameByRules(
      {
        enableWorkshopIdPrefix: true,
        enableGroupPrefix: true,
        convertFullwidthToHalfwidth: true,
        replaceDots: true,
        cleanNonAscii: true,
        invalidCharReplace: replacement,
        maxFilenameLength: 0,
        enableRemoveDoubleSpaces: true,
        measureUtf8PathLimit: true,
      },
      {
        workshopId: '2814104912',
        groupName: 'Campaigns',
        title: '  Chernobyl：Chapter  One（v2.4）中Part! ',
      },
    );
    expect(out).toBe(expected);
  });

  it('summarizes batch reports accurately', () => {
    const summary = summarizeBatchReport({
      items: [
        { addonId: 'a', status: 'applied' },
        { addonId: 'b', status: 'unchanged' },
        { addonId: 'c', status: 'failed', error: { code: 'conflict', message: 'exists' } },
        { addonId: 'd', status: 'not_attempted' },
      ],
    });
    expect(summary).toEqual({
      applied: 1,
      unchanged: 1,
      failed: 1,
      notAttempted: 1,
      hasIssue: true,
    });
  });

  it('matches addons directly by map ID, .bsp filename, console map command, #id, and Workshop URL', () => {
    const addon = makeSampleAddon({
      workshopId: '2814104912',
      title: 'Chernobyl: Chapter One',
      maps: [
        { code: 'chernobyl01_docks', name: 'Pripyat Docks' },
        { code: 'c99m2_reactor', name: 'Reactor Core' },
      ],
    });

    expect(matchesAddonSearch(addon, 'chernobyl01_docks')).toBe(true);
    expect(matchesAddonSearch(addon, 'c99m2')).toBe(true);
    expect(matchesAddonSearch(addon, 'c99m2_reactor.bsp')).toBe(true);
    expect(matchesAddonSearch(addon, 'maps/c99m2_reactor.bsp')).toBe(true);
    expect(matchesAddonSearch(addon, 'maps\\chernobyl01_docks.bsp')).toBe(true);
    expect(matchesAddonSearch(addon, 'map chernobyl01_docks')).toBe(true);
    expect(matchesAddonSearch(addon, 'map c99')).toBe(true);
    expect(matchesAddonSearch(addon, 'map "chernobyl01_docks" coop')).toBe(true);
    expect(matchesAddonSearch(addon, 'changelevel c99m2_reactor.bsp')).toBe(true);
    expect(matchesAddonSearch(addon, 'changelevel2 c99m2_reactor')).toBe(true);
    expect(matchesAddonSearch(addon, 'ss_map chernobyl01_docks versus')).toBe(true);
    expect(matchesAddonSearch(addon, '#2814104912')).toBe(true);
    expect(matchesAddonSearch(addon, '#0002814104912')).toBe(true);
    expect(matchesAddonSearch(addon, '0002814104912')).toBe(true);
    expect(
      matchesAddonSearch(
        addon,
        'https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912',
      ),
    ).toBe(true);

    // Non-command phrase starting with "map " must not falsely match a map code containing only the second word
    const packAddon = makeSampleAddon({
      title: 'Urban Props',
      maps: [{ code: 'c99m2_pack', name: 'Storage Yard' }],
    });
    expect(matchesAddonSearch(packAddon, 'map pack')).toBe(false);
    expect(matchesAddonSearch(packAddon, 'map c99m2_pack')).toBe(true);

    // Under title redaction, map code remains searchable while map display name does not leak
    expect(matchesAddonSearch(addon, 'c99m2_reactor', { redactTitle: true })).toBe(true);
    expect(matchesAddonSearch(addon, 'Reactor Core', { redactTitle: true })).toBe(false);
  });

  it('translates plain and parameterized backend i18n keys with safe fallback', () => {
    const mockT = (key: string, options?: Record<string, unknown>): string => {
      if (key === 'game.errors.unhookedStartupVpkLocked') {
        return 'Locked startup VPK';
      }
      if (key === 'game.errors.activeMapUnload') {
        return `Cannot unload ${String(options?.title)} on ${String(options?.map)}`;
      }
      return key;
    };

    expect(translateBackendMessage('game.errors.unhookedStartupVpkLocked', mockT)).toBe(
      'Locked startup VPK',
    );
    expect(
      translateBackendMessage(
        'i18n:game.errors.activeMapUnload:{"title":"Chernobyl","map":"c1m1_hotel"}',
        mockT,
      ),
    ).toBe('Cannot unload Chernobyl on c1m1_hotel');
    expect(translateBackendMessage('Internal I/O failure', mockT)).toBe('Internal I/O failure');
  });

  it('caps auto-renamed paths at 127 UTF-8 bytes and locks UTF-8 measurement on non-Windows', () => {
    const baseDir = '/home/player/.local/share/Steam/steamapps/common/Left 4 Dead 2/left4dead2/addons';
    const rules = {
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
    const fileName = previewFilenameByRules(
      rules,
      {
        workshopId: '2814104912',
        groupName: 'Campaigns',
        title: '中文战役超长标题测试一二三四五六七八九十',
      },
      { baseDir },
    );
    expect(fileName.endsWith('.vpk')).toBe(true);
    expect(measureUtf8Bytes(`${baseDir}/${fileName}`)).toBeLessThanOrEqual(127);

    // Truncating onto a Windows reserved stem prepends '_' while keeping total bytes <= 127
    const tightDir = 'a'.repeat(119); // + '/' + '_CO.vpk' (7) = 127
    expect(sanitizeVpkFilename('CON_very_long_addon.vpk', rules, { baseDir: tightDir })).toBe(
      '_CO.vpk',
    );

    expect(isWindowsHost('windows')).toBe(true);
    expect(isWindowsHost('linux')).toBe(false);
    expect(isWindowsHost('darwin')).toBe(false);
    expect(normalizeRenameRules({ ...rules, measureUtf8PathLimit: false }, 'linux').measureUtf8PathLimit).toBe(true);
    expect(normalizeRenameRules({ ...rules, measureUtf8PathLimit: false }, 'windows').measureUtf8PathLimit).toBe(false);
    expect(isValidMaxFilenameLength(0)).toBe(true);
    expect(isValidMaxFilenameLength(4)).toBe(false);
    expect(isValidMaxFilenameLength(9)).toBe(false);
    expect(isValidMaxFilenameLength(10)).toBe(true);

    // Leading dots stripped before maxFilenameLength truncation & reserved-stem prefix stays bounded/idempotent
    const noDotsMax10 = { ...rules, replaceDots: false, maxFilenameLength: 10 };
    expect(sanitizeVpkFilename('...abcdefgh.vpk', noDotsMax10)).toBe('abcdef.vpk');
    const reservedMax10 = sanitizeVpkFilename('CON.12345.vpk', noDotsMax10);
    expect(reservedMax10).toBe('_CON.1.vpk');
    expect(sanitizeVpkFilename(reservedMax10, noDotsMax10)).toBe(reservedMax10);
  });
});
