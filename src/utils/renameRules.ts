import {
  L4D2_MAX_ADDON_PATH_BYTES,
  MIN_MAX_FILENAME_LENGTH,
  type RenameRuleConfig,
} from '../api/ipc';
import { stripVpkExtension } from './addonNames';

const WIN_INVALID_RE = /[\\/:*?"<>|]/g;
const WIN_RESERVED_RE = /^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$/i;
const UTF8_ENCODER = new TextEncoder();

export type RenameBoolRuleKey =
  | 'enableWorkshopIdPrefix'
  | 'enableGroupPrefix'
  | 'convertFullwidthToHalfwidth'
  | 'replaceDots'
  | 'cleanNonAscii'
  | 'enableRemoveDoubleSpaces';

export const RENAME_BOOL_RULE_OPTIONS: ReadonlyArray<{
  key: RenameBoolRuleKey;
  labelKey: string;
}> = [
  { key: 'enableWorkshopIdPrefix', labelKey: 'settings.workshopIdPrefix' },
  { key: 'enableGroupPrefix', labelKey: 'settings.groupPrefix' },
  { key: 'convertFullwidthToHalfwidth', labelKey: 'settings.convertFullwidthToHalfwidth' },
  { key: 'replaceDots', labelKey: 'settings.replaceDots' },
  { key: 'cleanNonAscii', labelKey: 'settings.cleanNonAscii' },
  { key: 'enableRemoveDoubleSpaces', labelKey: 'settings.removeDoubleSpaces' },
];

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
