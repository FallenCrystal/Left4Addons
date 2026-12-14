import { formatBytes as formatByteCount, formatErrorMessage } from '../../src/shared/format';

export { formatErrorMessage };

export function parseWorkshopIdsInput(raw: string): string[] {
  const matches = raw.match(/\b[1-9]\d{2,19}\b/g);
  if (!matches) return [];
  return Array.from(new Set(matches));
}

export function formatBytes(bytes?: number): string {
  return bytes === undefined || bytes === null ? '—' : formatByteCount(bytes, false);
}

export function formatUnixSeconds(ts?: number): string {
  if (!ts) return '—';
  return new Date(ts * 1000).toLocaleString();
}

export function formatIsoTime(iso?: string): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString();
}
