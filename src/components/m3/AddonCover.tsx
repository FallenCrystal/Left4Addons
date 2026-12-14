import { createElement, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Box, Crosshair, Eye, EyeOff, FileCode2, Image as ImageIcon,
  LayoutTemplate, Map as MapIcon, Music, Palette, Skull, User, type LucideIcon,
} from 'lucide-react';
import { isTauriRuntime, readCachedImage, workshopCoverUrl } from '../../api/ipc';
import type { CoverFilterMode, FilterEvaluationDisplay } from '../../utils/contentFilter';
import { FilterProgress } from './ContentFilterIndicators';

export type { CoverFilterMode };

const cacheUrlMap = new Map<string, string>();
const inFlightCacheLoads = new Map<string, Promise<string | null>>();

function resolveDirectUrl(src?: string): string | undefined {
  if (!src) return;
  if (/^(?:https?:)?\/\//i.test(src)) {
    const remoteUrl = src.startsWith('//') ? `https:${src}` : src;
    return isTauriRuntime() ? workshopCoverUrl(remoteUrl) : remoteUrl;
  }
  if (src.startsWith('data:') || src.startsWith('blob:') || (src.startsWith('/') && !src.includes('\\') && !/\p{Cc}/u.test(src))) {
    return src;
  }
}

function isLocalCacheKey(src?: string): boolean {
  return Boolean(src && /^[a-zA-Z0-9._-]+\.(?:jpe?g|png|webp)$/i.test(src) && !src.includes('..'));
}

function loadCachedImageUrl(cacheKey: string): Promise<string | null> {
  const cached = cacheUrlMap.get(cacheKey);
  if (cached) return Promise.resolve(cached);
  const existing = inFlightCacheLoads.get(cacheKey);
  if (existing) return existing;

  const lower = cacheKey.toLowerCase();
  const mime = lower.endsWith('.png') ? 'image/png' : lower.endsWith('.webp') ? 'image/webp' : 'image/jpeg';
  const promise = readCachedImage(cacheKey)
    .then((bytes) => {
      const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: mime }));
      cacheUrlMap.set(cacheKey, url);
      return url;
    })
    .catch(() => null)
    .finally(() => { inFlightCacheLoads.delete(cacheKey); });

  inFlightCacheLoads.set(cacheKey, promise);
  return promise;
}

function hashSeed(input: string): number {
  let hash = 0;
  for (let i = 0; i < input.length; i += 1) hash = (hash * 31 + input.charCodeAt(i)) >>> 0;
  return hash;
}

const CATEGORY_ICONS = new Map<string, LucideIcon>([
  ['Campaign', MapIcon],
  ['Campaigns', MapIcon],
  ['Map', MapIcon],
  ['Maps', MapIcon],
  ['Survivor', User],
  ['Survivors', User],
  ['Weapon', Crosshair],
  ['Weapons', Crosshair],
  ['Audio', Music],
  ['Sounds', Music],
  ['Script', FileCode2],
  ['Scripts', FileCode2],
  ['Infected', Skull],
  ['UI', LayoutTemplate],
  ['Skin', Palette],
]);

const TONAL_PAIR_VARS = [
  ['var(--md-sys-color-primary-container)', 'var(--md-sys-color-on-primary-container)'],
  ['var(--md-sys-color-secondary-container)', 'var(--md-sys-color-on-secondary-container)'],
  ['var(--md-sys-color-tertiary-container)', 'var(--md-sys-color-on-tertiary-container)'],
] as const;

export interface AddonCoverProps {
  src?: string;
  fallbackSrc?: string;
  title: string;
  category?: string;
  compact?: boolean;
  filterMode?: CoverFilterMode;
  evaluation?: FilterEvaluationDisplay & { blurWholeCard?: boolean };
  allowPeek?: boolean;
}

export function AddonCover({
  src,
  fallbackSrc,
  title,
  category,
  compact = false,
  filterMode = 'none',
  evaluation,
  allowPeek = false,
}: AddonCoverProps) {
  const { t } = useTranslation();
  const srcKey = `${src ?? ''}|${fallbackSrc ?? ''}`;
  const resetKey = `${filterMode}|${srcKey}`;

  const [trackedSrcKey, setTrackedSrcKey] = useState(srcKey);
  const [trackedResetKey, setTrackedResetKey] = useState(resetKey);
  const [failedCandidates, setFailedCandidates] = useState<string[]>([]);
  const [resolvedCacheUrls, setResolvedCacheUrls] = useState<Record<string, string>>({});
  const [lazyLoaded, setLazyLoaded] = useState(false);
  const [peeked, setPeeked] = useState(false);

  if (trackedSrcKey !== srcKey) {
    setTrackedSrcKey(srcKey);
    if (failedCandidates.length > 0) setFailedCandidates([]);
  }
  if (trackedResetKey !== resetKey) {
    setTrackedResetKey(resetKey);
    if (lazyLoaded) setLazyLoaded(false);
    if (peeked) setPeeked(false);
  }

  const markFailed = (candidate: string) =>
    setFailedCandidates((prev) => (prev.includes(candidate) ? prev : [...prev, candidate]));

  const validCandidates = [src, fallbackSrc].filter(
    (v, idx, arr): v is string =>
      Boolean(v) &&
      arr.indexOf(v) === idx &&
      Boolean(resolveDirectUrl(v) || (isTauriRuntime() && isLocalCacheKey(v))),
  );
  const nonFailedCandidates = validCandidates.filter((c) => !failedCandidates.includes(c));
  const hasValidCandidate = nonFailedCandidates.length > 0;

  const isLazyDeferred = filterMode === 'lazy' && hasValidCandidate && !lazyLoaded;
  const skipImageLoad = filterMode === 'hide' || isLazyDeferred;
  const isPeeked = allowPeek && peeked;
  const showFailureNotice = evaluation?.failureDisplay === 'notice';

  const activeSrc = skipImageLoad ? undefined : nonFailedCandidates[0];
  const directUrl = resolveDirectUrl(activeSrc);
  const shouldLoadCache = Boolean(
    !skipImageLoad && activeSrc && !directUrl && isTauriRuntime() && isLocalCacheKey(activeSrc),
  );
  const cachedImmediate = shouldLoadCache && activeSrc ? cacheUrlMap.get(activeSrc) : undefined;
  const cachedStateUrl = shouldLoadCache && activeSrc ? resolvedCacheUrls[activeSrc] : undefined;

  useEffect(() => {
    if (!shouldLoadCache || !activeSrc || cachedImmediate || cachedStateUrl) return;
    let active = true;
    void loadCachedImageUrl(activeSrc).then((url) => {
      if (!active) return;
      if (!url) markFailed(activeSrc);
      else
        setResolvedCacheUrls((prev) =>
          prev[activeSrc] === url ? prev : { ...prev, [activeSrc]: url },
        );
    });
    return () => {
      active = false;
    };
  }, [shouldLoadCache, activeSrc, cachedImmediate, cachedStateUrl]);

  if (filterMode === 'hide') {
    return (
      <div className="l4a-cover-filtered" data-filter-mode="hide" data-compact={String(compact)}>
        {evaluation?.pendingEvaluation ? (
          !evaluation.blurWholeCard && <FilterProgress size={compact ? 15 : 22} />
        ) : (
          <>
            <EyeOff size={compact ? 15 : 22} strokeWidth={1.8} />
            {!compact && (
              <span className="l4a-cover-filter-label">
                {t(showFailureNotice ? 'filter.unverifiedImageHidden' : 'filter.imageHidden')}
              </span>
            )}
          </>
        )}
      </div>
    );
  }

  if (isLazyDeferred) {
    const lazyText = t('filter.lazyLoadPreview');
    return (
      <div className="l4a-cover-filtered" data-filter-mode="lazy" data-compact={String(compact)}>
        <button
          type="button"
          className="l4a-cover-lazy-btn"
          data-compact={String(compact)}
          aria-label={lazyText}
          onClick={(e) => {
            e.stopPropagation();
            setLazyLoaded(true);
          }}
        >
          <ImageIcon size={compact ? 14 : 16} />
          {!compact && <span>{lazyText}</span>}
        </button>
      </div>
    );
  }

  const resolvedUrl = directUrl ?? cachedImmediate ?? cachedStateUrl;
  const pair = TONAL_PAIR_VARS[hashSeed(title) % TONAL_PAIR_VARS.length];

  const visualContent = activeSrc && resolvedUrl ? (
    <img src={resolvedUrl} alt={title} className="l4a-cover-img" loading="lazy" draggable={false} onError={() => markFailed(activeSrc)} />
  ) : (
    <div className="l4a-cover-fallback" style={{ backgroundColor: pair[0], color: pair[1] }}>
      <div
        style={{
          position: 'absolute', width: compact ? 42 : 120, height: compact ? 42 : 120,
          borderRadius: '32%', backgroundColor: 'currentColor', opacity: 0.08, transform: 'rotate(24deg) translate(28%, 18%)',
        }}
      />
      <div style={{ opacity: 0.85, display: 'grid', placeItems: 'center' }}>
        {createElement((category ? CATEGORY_ICONS.get(category) : undefined) ?? Box, {
          size: compact ? 18 : 30,
          strokeWidth: 1.6,
        })}
      </div>
    </div>
  );

  if (filterMode === 'blur' && hasValidCandidate) {
    const blurred = !isPeeked;
    return (
      <div className="l4a-cover-blur-wrap" data-filter-mode="blur" data-blurred={String(blurred)}>
        <div className="l4a-cover-blur-stage" data-blurred={String(blurred)}>{visualContent}</div>
        <div className="l4a-cover-blur-overlay" data-compact={String(compact)}>
          {allowPeek && !compact ? (
            <button type="button" className="l4a-cover-peek-btn" onClick={(e) => { e.stopPropagation(); setPeeked((v) => !v); }}>
              {isPeeked ? <EyeOff size={13} /> : <Eye size={13} />}
              <span>{isPeeked ? t('filter.peekHide') : t('filter.peekShow')}</span>
            </button>
          ) : blurred ? (
            <span className="md-pill" data-tone="surface">
              <EyeOff size={12} />
              {!compact && t(showFailureNotice ? 'filter.unverifiedImageBlurred' : 'filter.blurredImage')}
            </span>
          ) : null}
        </div>
      </div>
    );
  }

  return visualContent;
}
