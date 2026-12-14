import type { AddonBatchReport } from '../api/ipc';
import {
  buildWorkshopUrl,
  formatBytes,
  formatErrorMessage,
  formatTimestamp,
} from '../shared/format';

export { buildWorkshopUrl, formatBytes, formatErrorMessage, formatTimestamp };
export {
  formatAddonDisplayName,
  formatBundleMemberLabel,
  resolveAddonMetadataTitle,
  stripLeadingBracketPrefixes,
  stripVpkExtension,
} from './addonNames';
export {
  RENAME_BOOL_RULE_OPTIONS,
  isValidMaxFilenameLength,
  isWindowsHost,
  measureUtf8Bytes,
  normalizeRenameRules,
  previewFilenameByRules,
  sanitizeVpkFilename,
  type RenameBoolRuleKey,
  type RenamePathLimitOptions,
} from './renameRules';
export { matchesAddonSearch, type AddonSearchRedactionOptions } from './addonSearch';

const MAX_U64 = 18446744073709551615n;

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

function normalizePositiveU64(digits: string): string | null {
  if (!/^\d+$/.test(digits)) return null;
  try {
    const val = BigInt(digits);
    return val > 0n && val <= MAX_U64 ? val.toString() : null;
  } catch {
    return null;
  }
}

export function extractWorkshopLinkId(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || /[\\\s\p{Cc}]/u.test(trimmed)) return null;

  const steamProtoMatch = trimmed.match(/^steam:\/\/url\/CommunityFilePage\/(\d+)\/?$/i);
  if (steamProtoMatch) return normalizePositiveU64(steamProtoMatch[1]);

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
    if (host !== 'steamcommunity.com' && host !== 'www.steamcommunity.com') return null;
    const path = parsed.pathname.replace(/\/$/, '').toLowerCase();
    if (path !== '/sharedfiles/filedetails' && path !== '/workshop/filedetails') return null;
    const id = Array.from(parsed.searchParams).find(([key]) => key.toLowerCase() === 'id')?.[1];
    return id !== undefined ? normalizePositiveU64(id) : null;
  } catch {
    return null;
  }
}

export function extractWorkshopIdInput(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  return (
    normalizePositiveU64(trimmed.startsWith('#') ? trimmed.slice(1) : trimmed) ??
    extractWorkshopLinkId(trimmed)
  );
}

export function getFileBaseName(path?: string | null): string {
  if (!path) return '—';
  const parts = path.replace(/\\/g, '/').split('/');
  return parts[parts.length - 1] || path;
}

interface BatchSummaryCounts {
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

export function buildSteamProtocolUrl(workshopId: string): string {
  return `steam://url/CommunityFilePage/${workshopId}`;
}

type BackendTranslateFn = (key: string, options?: Record<string, unknown>) => string;

function tryTranslate(
  t: BackendTranslateFn,
  key: string,
  options?: Record<string, unknown>,
): string | null {
  const translated = t(key, options);
  return translated && translated !== key ? translated : null;
}

export function translateBackendMessage(raw: string, t: BackendTranslateFn): string {
  const trimmed = raw.trim();
  if (!trimmed) return raw;
  if (trimmed.startsWith('i18n:')) {
    const rest = trimmed.slice('i18n:'.length);
    const colonIdx = rest.indexOf(':');
    if (colonIdx > 0) {
      const key = rest.slice(0, colonIdx);
      let options: Record<string, unknown> | undefined;
      try {
        const parsed: unknown = JSON.parse(rest.slice(colonIdx + 1));
        if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
          options = parsed as Record<string, unknown>;
        }
      } catch {
        // Ignore invalid JSON payload and fall back to key-only translation.
      }
      return tryTranslate(t, key, options) ?? trimmed;
    }
    return tryTranslate(t, rest) ?? trimmed;
  }
  if (/^(?:game|toast|dialogs|settings|filter|priority)\.[A-Za-z0-9_.]+$/.test(trimmed)) {
    return tryTranslate(t, trimmed) ?? raw;
  }
  return raw;
}
