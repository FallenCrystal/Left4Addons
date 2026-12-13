import {
  L4D2_MAX_ADDON_PATH_BYTES,
  MIN_MAX_FILENAME_LENGTH,
  type AddonBatchReport,
  type AddonNamePreference,
  type AddonSummary,
  type RenameRuleConfig,
} from '../api/ipc';
import { matchesContentTagSearch } from './contentTags';

const MAX_U64 = 18446744073709551615n;

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exp;
  return `${value >= 100 || exp === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[exp]}`;
}

export function formatSpeed(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return '0 B/s';
  return `${formatBytes(bytesPerSec)}/s`;
}

export function formatCompactNumber(value?: number): string {
  if (value === undefined || value === null || !Number.isFinite(value)) return '—';
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}K`;
  return String(value);
}

export function formatTimestamp(value?: number | string | null): string {
  if (value === undefined || value === null || value === '') return '—';
  const date =
    typeof value === 'number'
      ? new Date(value > 1e12 ? value : value * 1000)
      : new Date(value);
  if (Number.isNaN(date.getTime())) return '—';
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, '0');
  const d = String(date.getDate()).padStart(2, '0');
  const hh = String(date.getHours()).padStart(2, '0');
  const mm = String(date.getMinutes()).padStart(2, '0');
  return `${y}-${m}-${d} ${hh}:${mm}`;
}

function normalizePositiveU64(digits: string): string | null {
  if (!/^\d+$/.test(digits)) return null;
  try {
    const val = BigInt(digits);
    if (val <= 0n || val > MAX_U64) return null;
    return val.toString();
  } catch {
    return null;
  }
}

export function extractWorkshopLinkId(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || /[\\\s\p{Cc}]/u.test(trimmed)) return null;

  const steamProtoMatch = trimmed.match(/^steam:\/\/url\/CommunityFilePage\/(\d+)\/?$/i);
  if (steamProtoMatch) {
    return normalizePositiveU64(steamProtoMatch[1]);
  }

  let candidate: string;
  if (/^https?:\/\//i.test(trimmed)) {
    candidate = trimmed;
  } else if (/^(?:www\.)?steamcommunity\.com\//i.test(trimmed)) {
    candidate = `https://${trimmed}`;
  } else {
    return null;
  }

  try {
    const parsed = new URL(candidate);
    if (parsed.username || parsed.password || parsed.port) return null;
    const host = parsed.hostname.toLowerCase();
    if (host !== 'steamcommunity.com' && host !== 'www.steamcommunity.com') {
      return null;
    }
    const path = parsed.pathname.replace(/\/$/, '').toLowerCase();
    if (path !== '/sharedfiles/filedetails' && path !== '/workshop/filedetails') {
      return null;
    }
    const id = Array.from(parsed.searchParams).find(([key]) => key.toLowerCase() === 'id')?.[1];
    if (id !== undefined) {
      return normalizePositiveU64(id);
    }
  } catch {
    return null;
  }
  return null;
}

export function extractWorkshopIdInput(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;

  const numericCandidate = trimmed.startsWith('#') ? trimmed.slice(1) : trimmed;
  const direct = normalizePositiveU64(numericCandidate);
  if (direct) return direct;

  return extractWorkshopLinkId(trimmed);
}

export function getFileBaseName(path?: string | null): string {
  if (!path) return '—';
  const normalized = path.replace(/\\/g, '/');
  const parts = normalized.split('/');
  return parts[parts.length - 1] || path;
}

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

const WIN_INVALID_RE = /[\\/:*?"<>|]/g;
const WIN_RESERVED_RE = /^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$/i;
const UTF8_ENCODER = new TextEncoder();

export interface RenamePathLimitOptions {
  baseDir?: string;
}

export function isWindowsHost(hostOs?: string): boolean {
  if (hostOs) {
    return hostOs === 'windows';
  }
  if (typeof navigator !== 'undefined') {
    const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
    const platform = nav.userAgentData?.platform || nav.platform || nav.userAgent || '';
    return /^(?:win(?:32|64|dows)?)\b|\bwindows\b/i.test(platform);
  }
  return false;
}

export function normalizeRenameRules(rules: RenameRuleConfig, hostOs?: string): RenameRuleConfig {
  if (!isWindowsHost(hostOs)) {
    return rules.measureUtf8PathLimit ? rules : { ...rules, measureUtf8PathLimit: true };
  }
  return rules;
}

export function measureUtf8Bytes(text: string): number {
  return UTF8_ENCODER.encode(text).length;
}

function joinPathForMeasurement(baseDir: string, fileName: string): string {
  if (baseDir.endsWith('/') || baseDir.endsWith('\\')) {
    return `${baseDir}${fileName}`;
  }
  const sep = baseDir.includes('\\') && !baseDir.includes('/') ? '\\' : '/';
  return `${baseDir}${sep}${fileName}`;
}

function clampStemToPathLimit(stem: string, baseDir: string): string {
  const fits = (candidateStem: string) =>
    measureUtf8Bytes(joinPathForMeasurement(baseDir, `${candidateStem}.vpk`)) <=
    L4D2_MAX_ADDON_PATH_BYTES;

  if (fits(stem)) {
    return `${stem}.vpk`;
  }

  const chars = Array.from(stem);
  let lo = 1;
  let hi = chars.length;
  let best = 1;
  while (lo <= hi) {
    const mid = Math.floor((lo + hi) / 2);
    const candidate = chars.slice(0, mid).join('');
    if (fits(candidate)) {
      best = mid;
      lo = mid + 1;
    } else {
      if (mid === 1) break;
      hi = mid - 1;
    }
  }

  let truncated = chars.slice(0, best).join('').replace(/[.\s]+$/g, '');
  if (!truncated) {
    truncated = chars[0];
  }
  if (WIN_RESERVED_RE.test(truncated.split('.', 1)[0])) {
    const prefixed = Array.from(`_${truncated}`);
    while (prefixed.length > 1 && !fits(prefixed.join(''))) {
      prefixed.pop();
      while (
        prefixed.length > 1 &&
        (prefixed[prefixed.length - 1] === '.' || prefixed[prefixed.length - 1] === ' ')
      ) {
        prefixed.pop();
      }
    }
    truncated = prefixed.join('');
  }
  return `${truncated}.vpk`;
}

export function isValidMaxFilenameLength(value: number): boolean {
  return value === 0 || (Number.isInteger(value) && value >= MIN_MAX_FILENAME_LENGTH);
}

function convertFullwidthToHalfwidth(text: string): string {
  return text.replace(/[\u3000\uff01-\uff5e]/g, (ch) => {
    const code = ch.charCodeAt(0);
    return code === 0x3000 ? ' ' : String.fromCharCode(code - 0xfee0);
  });
}

export function previewFilenameByRules(
  rules: RenameRuleConfig,
  sample: { workshopId?: string; groupName?: string; title: string },
  options?: RenamePathLimitOptions,
): string {
  const parts: string[] = [];
  if (rules.enableWorkshopIdPrefix && sample.workshopId) {
    parts.push(`[${sample.workshopId}]`);
  }
  if (rules.enableGroupPrefix && sample.groupName?.trim()) {
    parts.push(`[${sample.groupName.trim()}]`);
  }
  parts.push(sample.title.trim());
  return sanitizeVpkFilename(parts.join(' '), rules, options);
}

function truncateStemToMaxChars(stem: string, maxBase: number): string {
  const chars = Array.from(stem);
  const bounded = chars.length > maxBase ? chars.slice(0, maxBase).join('') : stem;
  return bounded.replace(/^[.\s]+|[.\s]+$/g, '');
}

export function sanitizeVpkFilename(
  rawName: string,
  rules: RenameRuleConfig,
  options?: RenamePathLimitOptions,
): string {
  const base = stripVpkExtension(rawName);
  let out = base.replace(/\p{Cc}/gu, '');

  if (rules.convertFullwidthToHalfwidth) {
    out = convertFullwidthToHalfwidth(out);
  }
  if (rules.replaceDots) {
    out = out.replace(/\./g, '_');
  }
  out = out.replace(WIN_INVALID_RE, '_');

  if (rules.cleanNonAscii) {
    const rep =
      rules.invalidCharReplace === 'space'
        ? ' '
        : rules.invalidCharReplace === 'empty'
          ? ''
          : '_';
    out = out.replace(/[^\p{ASCII}]/gu, rep);
  }

  out = out.trim();
  if (rules.enableRemoveDoubleSpaces) {
    out = out.replace(/ {2,}/g, ' ');
  }

  const maxBase = rules.maxFilenameLength > 0 ? Math.max(1, rules.maxFilenameLength - 4) : 0;
  let cleaned = out.replace(/^[.\s]+|[.\s]+$/g, '');
  if (maxBase > 0 && cleaned) {
    cleaned = truncateStemToMaxChars(cleaned, maxBase);
  }

  let stem = cleaned || 'addon';
  if (WIN_RESERVED_RE.test(stem.split('.', 1)[0])) {
    stem = `_${stem}`;
    if (maxBase > 0) {
      stem = truncateStemToMaxChars(stem, maxBase) || 'addon';
    }
  }

  const baseDir = options?.baseDir?.trim();
  if (baseDir) {
    return clampStemToPathLimit(stem, baseDir);
  }
  return `${stem}.vpk`;
}

export interface BatchSummaryCounts {
  applied: number;
  unchanged: number;
  failed: number;
  notAttempted: number;
  hasIssue: boolean;
}

export function summarizeBatchReport(report: AddonBatchReport): BatchSummaryCounts {
  let applied = 0;
  let unchanged = 0;
  let failed = 0;
  let notAttempted = 0;

  for (const item of report.items) {
    if (item.status === 'applied') applied += 1;
    else if (item.status === 'unchanged') unchanged += 1;
    else if (item.status === 'failed') failed += 1;
    else notAttempted += 1;
  }

  return {
    applied,
    unchanged,
    failed,
    notAttempted,
    hasIssue: failed > 0 || Boolean(report.refreshError),
  };
}

export function buildWorkshopUrl(workshopId: string): string {
  return `https://steamcommunity.com/sharedfiles/filedetails/?id=${workshopId}`;
}

export function buildSteamProtocolUrl(workshopId: string): string {
  return `steam://url/CommunityFilePage/${workshopId}`;
}

export interface AddonSearchRedactionOptions {
  redactTitle?: boolean;
  redactDescription?: boolean;
  redactMeta?: boolean;
  redactTags?: boolean;
}

export function matchesAddonSearch(
  addon: AddonSummary,
  needle: string,
  redaction?: AddonSearchRedactionOptions,
): boolean {
  const raw = needle.trim();
  if (!raw) return true;
  const q = raw.toLowerCase();
  if (!redaction?.redactTitle) {
    if (addon.title.toLowerCase().includes(q)) return true;
    if (addon.addonTitle?.toLowerCase().includes(q)) return true;
    if (addon.workshopTitle?.toLowerCase().includes(q)) return true;
    if (!redaction?.redactMeta && addon.currentFileName?.toLowerCase().includes(q)) {
      return true;
    }
  }
  if (!redaction?.redactMeta && addon.author?.toLowerCase().includes(q)) return true;
  if (addon.workshopId) {
    const widLower = addon.workshopId.toLowerCase();
    if (widLower.includes(q)) return true;
    if (q.startsWith('#') && q.length > 1 && widLower.includes(q.slice(1))) return true;
    const parsedId = extractWorkshopIdInput(raw);
    if (parsedId && addon.workshopId === parsedId) return true;
  }
  if (addon.categories.some((c) => c.toLowerCase().includes(q))) return true;
  if (
    !redaction?.redactMeta &&
    !redaction?.redactTitle &&
    !redaction?.redactTags &&
    matchesContentTagSearch(addon.contentTags, q)
  ) {
    return true;
  }
  const mapPathNormalized = q.replace(/^(?:.*[\\/])?maps[\\/]/, '');
  const hasMapPathOrExt = mapPathNormalized !== q || mapPathNormalized.endsWith('.bsp');
  const bspStem = hasMapPathOrExt ? mapPathNormalized.replace(/\.bsp$/, '') : null;
  const consoleMapMatch = q.match(
    /^(?:map|changelevel2?|ss_map)\s+["']?([^\s"']+?)(?:\.bsp)?["']?(?:\s+(?:coop|versus|survival|scavenge|realism|mutation\w*))?\s*$/,
  );
  const consoleMapCode = consoleMapMatch
    ? consoleMapMatch[1].replace(/^(?:.*[\\/])?maps[\\/]/, '')
    : null;
  if (
    addon.maps.some((m) => {
      const codeLower = m.code.toLowerCase();
      return (
        codeLower.includes(q) ||
        (bspStem !== null && bspStem.length > 0 && codeLower.includes(bspStem)) ||
        (consoleMapCode !== null &&
          consoleMapCode.length > 0 &&
          codeLower.startsWith(consoleMapCode)) ||
        (!redaction?.redactTitle && m.name.toLowerCase().includes(q))
      );
    })
  ) {
    return true;
  }
  if (!redaction?.redactDescription) {
    const desc = addon.addonInfo.addondescription ?? addon.addonInfo.description;
    if (desc?.toLowerCase().includes(q)) return true;
  }
  return false;
}

export type BackendTranslateFn = (key: string, options?: Record<string, unknown>) => string;

export function translateBackendMessage(raw: string, t: BackendTranslateFn): string {
  const trimmed = raw.trim();
  if (!trimmed) return raw;
  if (trimmed.startsWith('i18n:')) {
    const rest = trimmed.slice('i18n:'.length);
    const colonIdx = rest.indexOf(':');
    if (colonIdx > 0) {
      const key = rest.slice(0, colonIdx);
      const jsonPart = rest.slice(colonIdx + 1);
      try {
        const parsed: unknown = JSON.parse(jsonPart);
        const options =
          parsed && typeof parsed === 'object' && !Array.isArray(parsed)
            ? (parsed as Record<string, unknown>)
            : undefined;
        const translated = t(key, options);
        return translated && translated !== key ? translated : trimmed;
      } catch {
        const translated = t(key);
        return translated && translated !== key ? translated : trimmed;
      }
    }
    const translated = t(rest);
    return translated && translated !== rest ? translated : trimmed;
  }
  if (/^(?:game|toast|dialogs|settings|filter|priority)\.[A-Za-z0-9_.]+$/.test(trimmed)) {
    const translated = t(trimmed);
    if (translated && translated !== trimmed) {
      return translated;
    }
  }
  return raw;
}
