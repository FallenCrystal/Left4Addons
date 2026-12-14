import type { AddonNamePreference, AddonSummary } from '../api/ipc';

export function stripVpkExtension(rawName: string): string {
  const trimmed = rawName.trim();
  const lower = trimmed.toLowerCase();
  const suffix = ['.vpk.disabled', '.disabled', '.vpk'].find((ext) => lower.endsWith(ext));
  return suffix ? trimmed.slice(0, -suffix.length) : trimmed;
}

const PLACEHOLDER_ADDON_TITLES = new Set([
  'addon',
  'addon_title',
  'addontitle',
  'my addon',
  'my add-on',
  'my first addon',
  'my first add-on',
  'untitled',
  'none',
  'n/a',
]);

function cleanMetadataTitle(value?: string | null): string | null {
  const trimmed = value?.trim();
  if (!trimmed) return null;
  if (PLACEHOLDER_ADDON_TITLES.has(trimmed.toLowerCase())) return null;
  if (/^workshop\s*#\d+$/i.test(trimmed)) return null;
  return trimmed;
}

export function stripLeadingBracketPrefixes(raw: string): string {
  return raw.replace(/^(?:\[[^\]]+\]\s*)+/, '').trim();
}

export function resolveAddonMetadataTitle(
  addon: AddonSummary,
  preference: 'workshop_title' | 'addon_title' = 'workshop_title',
): string {
  const wsTitle = cleanMetadataTitle(addon.workshopTitle);
  const adTitle =
    cleanMetadataTitle(addon.addonTitle) ?? cleanMetadataTitle(addon.addonInfo.addontitle);
  const rawTitle = cleanMetadataTitle(addon.title);
  const fileStem = addon.currentFileName ? stripVpkExtension(addon.currentFileName) : '';
  const hasCustomOverride = Boolean(
    rawTitle && rawTitle !== wsTitle && rawTitle !== adTitle && rawTitle !== fileStem,
  );

  const cleaned =
    preference === 'addon_title'
      ? (adTitle ?? (hasCustomOverride ? rawTitle : null) ?? wsTitle ?? rawTitle)
      : ((hasCustomOverride ? rawTitle : null) ?? wsTitle ?? adTitle ?? rawTitle);

  if (cleaned) return cleaned;
  return fileStem || addon.title;
}

export function formatAddonDisplayName(
  addon: AddonSummary,
  preference: AddonNamePreference = 'workshop_title',
): string {
  if (preference === 'file_name') {
    const fileStem = addon.currentFileName ? stripVpkExtension(addon.currentFileName) : '';
    if (fileStem) return fileStem;
    return resolveAddonMetadataTitle(addon, 'workshop_title');
  }
  return resolveAddonMetadataTitle(addon, preference);
}

const PART_OR_ASSET_MARKER_RE =
  /(?:part|pt|disc|dvd|vol|chapter|ch|ep|episode|pak|pack|assets?|resources?|models?|materials?|textures?|sounds?|media|分包|材质|模型|贴图|音效|主包|地图包|资源包|音频包)[\s._-]*\d*|第\s*[\d一二三四五六七八九十]+\s*[部章分卷包]|(?:[-_]+|\s+\()0*[1-9]\d?\)?$/i;

export function formatBundleMemberLabel(
  addon: AddonSummary,
  siblings: readonly AddonSummary[],
  preference: AddonNamePreference = 'workshop_title',
  bundleName?: string,
): string {
  const primary = formatAddonDisplayName(addon, preference);
  const key = primary.trim().toLowerCase();
  const collidingCount = siblings.reduce((acc, item) => {
    const label = formatAddonDisplayName(item, preference).trim().toLowerCase();
    return label === key ? acc + 1 : acc;
  }, 0);

  const fileStem = addon.currentFileName ? stripVpkExtension(addon.currentFileName) : '';
  const matchesGenericBundleName =
    siblings.length > 1 &&
    Boolean(bundleName && bundleName.trim().toLowerCase() === key) &&
    !PART_OR_ASSET_MARKER_RE.test(primary) &&
    PART_OR_ASSET_MARKER_RE.test(fileStem);

  if (collidingCount <= 1 && !matchesGenericBundleName) {
    return primary;
  }

  if (preference !== 'file_name') {
    const alternateTitle = (member: AddonSummary) =>
      preference === 'addon_title'
        ? cleanMetadataTitle(member.workshopTitle)
        : (cleanMetadataTitle(member.addonTitle) ??
          cleanMetadataTitle(member.addonInfo.addontitle));
    const altTitle = alternateTitle(addon);
    const altKey = altTitle?.toLowerCase();
    if (
      altTitle &&
      altKey !== key &&
      !siblings.some(
        (member) =>
          member.id !== addon.id &&
          (alternateTitle(member)?.toLowerCase() === altKey ||
            formatAddonDisplayName(member, preference).trim().toLowerCase() === altKey),
      )
    ) {
      return altTitle;
    }
  }
  if (fileStem && fileStem.toLowerCase() !== key) {
    return `${primary} · ${fileStem}`;
  }
  if (addon.workshopId) {
    return `${primary} · #${addon.workshopId}`;
  }
  return primary;
}
