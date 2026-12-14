import type { AddonBatchReport } from '../api/ipc';

export {
  formatAddonDisplayName,
  formatBundleMemberLabel,
  resolveAddonMetadataTitle,
  stripLeadingBracketPrefixes,
  stripVpkExtension,
} from './addonNames';
export {
  isValidMaxFilenameLength,
  isWindowsHost,
  measureUtf8Bytes,
  normalizeRenameRules,
  previewFilenameByRules,
  sanitizeVpkFilename,
  type RenamePathLimitOptions,
} from './renameRules';
export { matchesAddonSearch, type AddonSearchRedactionOptions } from './addonSearch';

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
