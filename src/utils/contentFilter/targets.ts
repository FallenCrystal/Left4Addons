import type {
  AddonSummary,
  ClientFilterConfig,
  FilterEvaluationTarget,
  FilterScoreTarget,
  WorkshopItemRecord,
} from '../../api/ipc';
import { stripVpkExtension } from '../format';

const UTF8_ENCODER = new TextEncoder();
const FNV_PRIME = 0x100000001b3n;
const MASK_64 = 0xffffffffffffffffn;

function pushUnique(urls: string[], value?: string): void {
  const trimmed = value?.trim();
  if (trimmed && !urls.includes(trimmed)) {
    urls.push(trimmed);
  }
}

function fnv1aHex(input: string): string {
  const bytes = UTF8_ENCODER.encode(input);
  let h1 = 0xcbf29ce484222325n;
  let h2 = 0x84222325cbf29ce4n;
  for (let idx = 0; idx < bytes.length; idx += 1) {
    const b = bytes[idx];
    h1 = ((h1 ^ BigInt(b)) * FNV_PRIME) & MASK_64;
    const shift = idx % 7;
    const rot = shift === 0 ? b : ((b << shift) | (b >>> (8 - shift))) & 0xff;
    h2 = ((h2 ^ BigInt(rot)) * FNV_PRIME) & MASK_64;
  }
  return `${h1.toString(16).padStart(16, '0')}${h2.toString(16).padStart(16, '0')}`;
}

function fmtF32Fixed4(v: number): string {
  const f = Math.fround(Number.isFinite(v) ? v : 0);
  const normalized = Object.is(f, -0) ? 0 : f;
  return normalized.toFixed(4);
}

function rustDebugScoreTarget(target: FilterScoreTarget): string {
  switch (target) {
    case 'gore':
      return 'Gore';
    case 'nsfw':
      return 'Nsfw';
    case 'max_category':
      return 'MaxCategory';
    case 'overall':
    default:
      return 'Overall';
  }
}

export function isAutomaticFilterTargetEnabled(
  targetKey: string,
  config: Pick<ClientFilterConfig, 'enabled' | 'applyToLibrary' | 'applyToWorkshop'>,
): boolean {
  return config.enabled &&
    (targetKey.startsWith('addon:') ? config.applyToLibrary : config.applyToWorkshop);
}

export function createDefaultFilterConfig(): ClientFilterConfig {
  return {
    enabled: false,
    applyToWorkshop: true,
    applyToLibrary: true,
    localCommand: '',
    localWorkingDir: null,
    autoStartLocalService: true,
    maxImages: 2,
    scoreTarget: 'overall',
    enableDirectFlag: true,
    flagThreshold: 0.72,
    flaggedAction: 'blur_card',
    failureDisplay: 'notice',
    subdivideModalities: true,
    modalityThreshold: 0.3,
  };
}

export function addonFilterKey(addonId: string): string {
  return `addon:${addonId}`;
}

export function workshopFilterKey(workshopId: string): string {
  return `ws:${workshopId}`;
}

export function collectAddonImageSources(addon: AddonSummary): string[] {
  const urls: string[] = [];
  const primaryCover = addon.coverImage?.trim() || addon.localCoverImage?.trim();
  pushUnique(urls, primaryCover);
  for (const m of addon.maps) {
    pushUnique(urls, m.imagePath);
  }
  pushUnique(urls, addon.localCoverImage);
  return urls;
}

export function collectWorkshopImageUrls(item: WorkshopItemRecord): string[] {
  const urls: string[] = [];
  pushUnique(urls, item.previewUrl);
  for (const preview of item.previews ?? []) {
    if (preview.previewType === 0 && preview.url) {
      pushUnique(urls, preview.url);
    }
  }
  return urls;
}

export function hasFilterableAddonContent(addon: AddonSummary): boolean {
  const desc = addon.addonInfo.addondescription ?? addon.addonInfo.description;
  return Boolean(
    addon.title?.trim() ||
      addon.addonTitle?.trim() ||
      addon.workshopTitle?.trim() ||
      addon.currentFileName?.trim() ||
      desc?.trim() ||
      addon.categories.length > 0 ||
      collectAddonImageSources(addon).length > 0,
  );
}

export function hasFilterableWorkshopContent(item: WorkshopItemRecord): boolean {
  return Boolean(
    item.title?.trim() ||
      item.description?.trim() ||
      item.tags.length > 0 ||
      collectWorkshopImageUrls(item).length > 0,
  );
}

function addonFilterTitle(addon: AddonSummary): string {
  const fileStem = addon.currentFileName && stripVpkExtension(addon.currentFileName);
  const titles = [addon.workshopTitle, addon.addonTitle, addon.title, fileStem];
  return [...new Set(titles.map((title) => title?.trim()).filter(Boolean))].join('\n');
}

export function buildAddonRevisionHint(addon: AddonSummary): string {
  const imageSources = collectAddonImageSources(addon);
  const description = (addon.addonInfo.addondescription ?? addon.addonInfo.description ?? '').trim();
  return [
    'v2',
    addon.contentHash ?? '',
    addon.localTimeUpdated ?? 0,
    addon.remoteTimeUpdated ?? 0,
    fnv1aHex(addonFilterTitle(addon)),
    fnv1aHex(description),
    addon.categories.join(','),
    imageSources.join('|'),
  ].join(':');
}

export function buildAddonFilterTarget(addon: AddonSummary): FilterEvaluationTarget {
  const imageSources = collectAddonImageSources(addon);
  const title = addonFilterTitle(addon);
  const description = addon.addonInfo.addondescription ?? addon.addonInfo.description;
  const revisionHint = buildAddonRevisionHint(addon);

  return {
    targetKey: addonFilterKey(addon.id),
    addonId: addon.id,
    workshopId: addon.workshopId,
    title,
    description: description?.trim() || undefined,
    tags: [...addon.categories],
    imageSources,
    revisionHint,
  };
}

export function buildWorkshopRevisionHint(
  item: WorkshopItemRecord,
  imageSources = collectWorkshopImageUrls(item),
): string {
  return fnv1aHex(JSON.stringify([
    item.timeUpdated ?? 0, item.title, item.description?.trim() ?? '', item.tags, imageSources,
  ]));
}

export function buildWorkshopFilterTarget(item: WorkshopItemRecord): FilterEvaluationTarget {
  const imageSources = collectWorkshopImageUrls(item);
  return {
    targetKey: workshopFilterKey(item.workshopId),
    workshopId: item.workshopId,
    title: item.title,
    description: item.description?.trim() || undefined,
    tags: [...item.tags],
    imageSources,
    revisionHint: buildWorkshopRevisionHint(item, imageSources),
  };
}

export function computeFilterPolicySignature(filter: ClientFilterConfig): string {
  const maxImages = Number.isFinite(filter.maxImages)
    ? Math.min(8, Math.max(1, Math.round(filter.maxImages)))
    : 2;

  const modePart = `local:cmd=${fnv1aHex((filter.localCommand ?? '').trim())}:cwd=${fnv1aHex((filter.localWorkingDir ?? '').trim())}:max=${maxImages}`;

  const raw = `v6|${modePart}|st=${rustDebugScoreTarget(filter.scoreTarget)}|df=${filter.enableDirectFlag}:${fmtF32Fixed4(filter.flagThreshold)}|sub=${filter.subdivideModalities}:${fmtF32Fixed4(filter.modalityThreshold)}`;
  return `pol_${fnv1aHex(raw)}`;
}
