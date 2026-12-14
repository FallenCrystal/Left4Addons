import type { WorkshopItemRecord } from './protocol.generated';

export function formatBytes(bytes: number, compactLarge = true): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exp;
  const digits = exp === 0 || (compactLarge && value >= 100) ? 0 : 1;
  return `${value.toFixed(digits)} ${units[exp]}`;
}

export function formatErrorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function formatTimestamp(value?: number | string | null): string {
  if (value === undefined || value === null || value === '' || value === 0) return '—';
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

export function buildWorkshopUrl(workshopId: string): string {
  return `https://steamcommunity.com/sharedfiles/filedetails/?id=${encodeURIComponent(workshopId)}`;
}

export function collectWorkshopImageUrls(
  item: Pick<WorkshopItemRecord, 'previewUrl' | 'previews'>,
): string[] {
  const urls: string[] = [];
  const push = (value?: string) => {
    const trimmed = value?.trim();
    if (trimmed && !urls.includes(trimmed)) {
      urls.push(trimmed);
    }
  };
  push(item.previewUrl);
  for (const preview of item.previews ?? []) {
    if (preview.previewType === 0 && preview.url) {
      push(preview.url);
    }
  }
  return urls;
}

