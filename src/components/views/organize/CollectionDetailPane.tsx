import { useEffect, useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  Bookmark,
  Download,
  ExternalLink,
  EyeOff,
  FolderPlus,
  Trash2,
} from 'lucide-react';
import type {
  AddonNamePreference,
  AddonSummary,
  TrackedCollectionRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  addonFilterKey,
  formatDiagnosticVerdictBadge,
  formatFilteredAddonTitle,
  getFilteredAddonFallbackCover,
  isAddonTitleRedacted,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatTimestamp } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { Button, EmptyState, IconButton, LinearProgress } from '../../m3/primitives';
import type { ExternalAddonFilter } from '../LibraryView';
import { OrganizeMemberRow } from './OrganizeShared';

export interface CollectionDetailPaneProps {
  collection: TrackedCollectionRecord | null;
  addonsByWorkshopId: Map<string, AddonSummary>;
  namePreference: AddonNamePreference;
  liveDownloads?: Record<string, LiveDownloadState>;
  busy: boolean;
  onDownloadWorkshopItem: (workshopId: string, title?: string) => void;
  onImportToFolder: (collectionId: string) => void;
  onOpenFilterInLibrary: (filter: ExternalAddonFilter) => void;
  onUntrackCollection: (collectionId: string) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onOpenInFileManager: (path: string) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
}

export function CollectionDetailPane({
  collection,
  addonsByWorkshopId,
  namePreference,
  liveDownloads,
  busy,
  onDownloadWorkshopItem,
  onImportToFolder,
  onOpenFilterInLibrary,
  onUntrackCollection,
  onSelectAddon,
  onOpenInFileManager,
  onToggleSingle,
}: CollectionDetailPaneProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { verdicts, revealCard, prioritizeFilterTargets } = filterCtx;

  const visibleWids = useMemo(() => {
    if (!collection) return [];
    return collection.memberWorkshopIds.filter((wid) => {
      const local = addonsByWorkshopId.get(wid);
      return !local || !resolveLibraryAddonCardFilter(local, filterCtx).hiddenCard;
    });
  }, [collection, addonsByWorkshopId, filterCtx]);

  const memberKeysSig = useMemo(() => {
    if (!collection) return '';
    const keys: string[] = [];
    const seen = new Set<string>();
    for (const wid of visibleWids) {
      const local = addonsByWorkshopId.get(wid);
      if (!local) continue;
      const key = addonFilterKey(local.id);
      if (!seen.has(key)) {
        seen.add(key);
        keys.push(key);
      }
    }
    return keys.join('\0');
  }, [collection, visibleWids, addonsByWorkshopId]);

  useEffect(() => {
    prioritizeFilterTargets(memberKeysSig ? memberKeysSig.split('\0') : [], {
      urgent: true,
      owner: 'organize-collection-pane',
    });
    return () => {
      prioritizeFilterTargets([], { urgent: true, owner: 'organize-collection-pane' });
    };
  }, [memberKeysSig, prioritizeFilterTargets]);

  if (!collection) {
    return <EmptyState icon={<Bookmark size={26} />} title={t('common.empty')} />;
  }

  const hiddenCount = collection.memberWorkshopIds.length - visibleWids.length;
  const total = visibleWids.length;
  const missing = visibleWids.filter(
    (wid) => addonsByWorkshopId.get(wid)?.installState !== 'installed',
  );
  const missingIdle = missing.filter((wid) => !liveDownloads?.[wid]);
  const installed = total - missing.length;
  const percent = total > 0 ? Math.round((installed / total) * 100) : 0;

  return (
    <div className="l4a-organize-detail-pane">
      <div className="l4a-pane-hero">
        <div className="l4a-pane-hero-lead">
          <div className="l4a-hero-avatar" aria-hidden="true">
            <Bookmark size={22} />
          </div>
          <div className="l4a-pane-hero-main">
            <div className="l4a-row-wrap" style={{ gap: 8 }}>
              <h2 className="md-title-large l4a-truncate">{collection.title}</h2>
              <span className="md-pill md-mono" data-tone="surface">
                #{collection.collectionId}
              </span>
            </div>

            {collection.description && (
              <p
                className="md-body-small selectable"
                style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
              >
                {collection.description}
              </p>
            )}

            <div className="md-chip-row" style={{ marginTop: 6 }}>
              {collection.autoSync && (
                <span className="md-pill" data-tone="primary">
                  {t('organize.autoSync')}
                </span>
              )}
              <span className="md-pill" data-tone="secondary">
                {t('organize.installedRatio', { installed, total })}
              </span>
              {collection.removedUpstreamIds.length > 0 && (
                <span className="md-pill" data-tone="error">
                  {t('organize.upstreamRemoved', { count: collection.removedUpstreamIds.length })}
                </span>
              )}
              {hiddenCount > 0 && (
                <span className="md-pill" data-tone="surface">
                  <EyeOff size={12} />
                  {t('filter.filteredCount', { count: hiddenCount })}
                </span>
              )}
              {collection.lastSyncedAt && (
                <span
                  className="md-body-small"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  {t('organize.lastSynced')} {formatTimestamp(collection.lastSyncedAt)}
                </span>
              )}
            </div>

            <div style={{ marginTop: 8, maxWidth: 420 }}>
              <LinearProgress value={percent} label={collection.title} />
            </div>
          </div>
        </div>

        <div className="l4a-pane-hero-actions">
          <Button
            variant="filled"
            size="sm"
            disabled={busy}
            icon={<FolderPlus size={14} />}
            onClick={() => onImportToFolder(collection.collectionId)}
          >
            {t('organize.importToFolder')}
          </Button>
          {missing.length > 0 && (
            <Button
              variant="tonal"
              size="sm"
              disabled={busy || missingIdle.length === 0}
              icon={<Download size={14} />}
              onClick={() => {
                for (const wid of missingIdle) {
                  const found = addonsByWorkshopId.get(wid);
                  const safeTitle =
                    found && !isAddonTitleRedacted(found, filterCtx) ? found.title : undefined;
                  onDownloadWorkshopItem(wid, safeTitle);
                }
              }}
            >
              {t('organize.downloadMissing', { count: missing.length })}
            </Button>
          )}
          <IconButton
            size="sm"
            label={t('organize.filterInLibrary')}
            onClick={() =>
              onOpenFilterInLibrary({
                label: collection.title,
                workshopIds: visibleWids,
              })
            }
          >
            <ExternalLink size={15} />
          </IconButton>
          <IconButton
            size="sm"
            label={t('organize.untrack')}
            disabled={busy}
            onClick={() => onUntrackCollection(collection.collectionId)}
          >
            <Trash2 size={15} />
          </IconButton>
        </div>
      </div>

      <div className="l4a-list">
        {visibleWids.length === 0 ? (
          <div
            style={{
              padding: 24,
              textAlign: 'center',
              color: 'var(--md-sys-color-on-surface-variant)',
            }}
          >
            {t('common.empty')}
          </div>
        ) : (
          visibleWids.map((wid) => {
            const local = addonsByWorkshopId.get(wid);
            const removed = collection.removedUpstreamIds.includes(wid);
            if (local && local.installState === 'installed') {
              return (
                <OrganizeMemberRow
                  key={local.id}
                  addon={local}
                  namePreference={namePreference}
                  busy={busy}
                  badge={
                    removed
                      ? { text: t('organize.memberRemoved'), tone: 'error' }
                      : { text: t('organize.memberInstalled'), tone: 'primary' }
                  }
                  onSelectAddon={onSelectAddon}
                  onOpenInFileManager={onOpenInFileManager}
                  onToggleSingle={onToggleSingle}
                />
              );
            }

            const localKey = local ? addonFilterKey(local.id) : undefined;
            const localVerdict = localKey ? verdicts[localKey] : undefined;
            const localFilter = local ? resolveLibraryAddonCardFilter(local, filterCtx) : null;
            const localLabel = local
              ? formatFilteredAddonTitle(local, namePreference, filterCtx, t)
              : `#${wid}`;
            const localDesc = local?.addonInfo.addondescription ?? local?.addonInfo.description;

            return (
              <div
                key={wid}
                className="l4a-list-row l4a-list-row-dense"
                style={{ cursor: local ? 'pointer' : 'default' }}
                data-blur-card={localFilter?.blurWholeCard ? 'true' : 'false'}
              >
                {localFilter && localKey && (
                  <FilterCardOverlay state={localFilter} onReveal={() => revealCard(localKey)} />
                )}
                <div
                  className="l4a-blur-row-inner"
                  inert={localFilter?.blurWholeCard || undefined}
                  aria-hidden={localFilter?.blurWholeCard || undefined}
                >
                  <div className="l4a-picker-thumb">
                    <AddonCover
                      compact
                      src={local?.coverImage}
                      fallbackSrc={
                        local ? getFilteredAddonFallbackCover(local, filterCtx) : undefined
                      }
                      title={localLabel}
                      category={local?.categories[0]}
                      filterMode={localFilter?.coverMode}
                      evaluation={localFilter ?? undefined}
                    />
                  </div>
                  {local ? (
                    <button
                      type="button"
                      className="l4a-card-trigger l4a-list-main"
                      onClick={() => onSelectAddon(local)}
                    >
                      <div className="l4a-row-wrap" style={{ gap: 6 }}>
                        <span className="md-title-small l4a-truncate">{localLabel}</span>
                        {localFilter && <FilterFailureBadge state={localFilter} />}
                        {localFilter?.exclusionInvalidated && (
                          <span className="md-pill" data-tone="error">
                            <AlertTriangle size={11} />
                            {t('filter.exclusionInvalidPill')}
                          </span>
                        )}
                        {localFilter?.showDiagnosticBadge && localVerdict && (
                          <span className="md-pill" data-tone="tertiary">
                            {formatDiagnosticVerdictBadge(localVerdict, localFilter, {
                              imageTag: t('filter.modImageShort'),
                              textTag: t('filter.modTextShort'),
                            })}
                          </span>
                        )}
                      </div>
                      <span
                        className="md-body-small md-mono"
                        style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                      >
                        #{wid}
                      </span>
                      {localFilter?.isBlurCardRevealed && (
                        <div className="l4a-revealed-desc">
                          {localFilter.redactDescription
                            ? t('filter.redactedDescription')
                            : localDesc?.trim() || t('filter.noDescription')}
                        </div>
                      )}
                    </button>
                  ) : (
                    <div className="l4a-list-main">
                      <span className="md-title-small l4a-truncate">{localLabel}</span>
                      <span
                        className="md-body-small md-mono"
                        style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                      >
                        #{wid}
                      </span>
                    </div>
                  )}
                  <div className="l4a-list-trailing">
                    <span className="md-pill" data-tone={removed ? 'error' : 'surface'}>
                      {removed ? t('organize.memberRemoved') : t('organize.memberMissing')}
                    </span>
                    {!removed && (
                      <Button
                        variant="tonal"
                        size="sm"
                        disabled={busy || Boolean(liveDownloads?.[wid])}
                        icon={<Download size={13} />}
                        onClick={() =>
                          onDownloadWorkshopItem(
                            wid,
                            local && !isAddonTitleRedacted(local, filterCtx)
                              ? local.title
                              : undefined,
                          )
                        }
                      >
                        {t('common.download')}
                      </Button>
                    )}
                  </div>
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
