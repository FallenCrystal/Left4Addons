import {
  buildWorkshopUrl,
  formatBytes as formatByteCount,
  formatErrorMessage,
  formatTimestamp,
} from '../../src/shared/format';

export { buildWorkshopUrl, formatErrorMessage, formatTimestamp };

export function parseWorkshopIdsInput(raw: string): string[] {
  const matches = raw.match(/\b[1-9]\d{2,19}\b/g);
  if (!matches) return [];
  return Array.from(new Set(matches));
}

export function formatBytes(bytes?: number): string {
  return bytes === undefined || bytes === null ? '—' : formatByteCount(bytes, false);
}
