import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { Bookmark, Download, ExternalLink, FolderPlus, Trash2 } from 'lucide-react';
import type {
  AddonNamePreference,
  AddonSummary,
  TrackedCollectionRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  isAddonTitleRedacted,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatTimestamp } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { Button, EmptyState, IconButton, LinearProgress } from '../../m3/primitives';
import type { ExternalAddonFilter } from '../LibraryView';
import { isRemoteUnavailable } from '../library/helpers';
import { usePrioritizeFilterKeys } from './helpers';
import {
  HiddenMemberCountPill,
  OrganizeMemberRow,
  OrganizePaneHero,
} from './OrganizeShared';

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

  const visibleWids = useMemo(() => {
    if (!collection) return [];
    return collection.memberWorkshopIds.filter((wid) => {
      const local = addonsByWorkshopId.get(wid);
      return !local || !resolveLibraryAddonCardFilter(local, filterCtx).hiddenCard;
    });
  }, [collection, addonsByWorkshopId, filterCtx]);

  const visibleLocalAddons = useMemo(
    () =>
      visibleWids
        .map((wid) => addonsByWorkshopId.get(wid))
        .filter((a): a is AddonSummary => Boolean(a)),
    [visibleWids, addonsByWorkshopId],
  );
  usePrioritizeFilterKeys(visibleLocalAddons, 'organize-collection-pane', { urgent: true });

  const removedSet = useMemo(
    () => new Set(collection?.removedUpstreamIds ?? []),
    [collection?.removedUpstreamIds],
  );

  if (!collection) {
    return <EmptyState icon={<Bookmark size={26} />} title={t('common.empty')} />;
  }

  const isUnavailable = (wid: string): boolean => {
    if (removedSet.has(wid)) return true;
    const local = addonsByWorkshopId.get(wid);
    return Boolean(local && isRemoteUnavailable(local));
  };

  const hiddenCount = collection.memberWorkshopIds.length - visibleWids.length;
  const total = visibleWids.length;
  const missing = visibleWids.filter(
    (wid) => addonsByWorkshopId.get(wid)?.installState !== 'installed',
  );
  const downloadableMissing = missing.filter((wid) => !isUnavailable(wid));
  const missingIdle = downloadableMissing.filter((wid) => !liveDownloads?.[wid]);
  const installed = total - missing.length;
  const percent = total > 0 ? Math.round((installed / total) * 100) : 0;

  return (
    <div className="l4a-organize-detail-pane">
      <OrganizePaneHero
        icon={<Bookmark size={22} />}
        title={collection.title}
        titleClassName="md-title-large"
        pills={
          <span className="md-pill md-mono" data-tone="surface">
            #{collection.collectionId}
          </span>
        }
        subtitle={
          collection.description ? (
            <p
              className="md-body-small selectable"
              style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
            >
              {collection.description}
            </p>
          ) : null
        }
        meta={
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
            <HiddenMemberCountPill count={hiddenCount} />
            {collection.lastSyncedAt && (
              <span
                className="md-body-small"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {t('organize.lastSynced')} {formatTimestamp(collection.lastSyncedAt)}
              </span>
            )}
          </div>
        }
        extra={
          <div style={{ marginTop: 8, maxWidth: 420 }}>
            <LinearProgress value={percent} label={collection.title} />
          </div>
        }
        actions={
          <>
            <Button
              variant="filled"
              size="sm"
              disabled={busy}
              icon={<FolderPlus size={14} />}
              onClick={() => onImportToFolder(collection.collectionId)}
            >
              {t('organize.importToFolder')}
            </Button>
            {downloadableMissing.length > 0 && (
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
                {t('organize.downloadMissing', { count: downloadableMissing.length })}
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
          </>
        }
      />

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
            const unavailable = isUnavailable(wid);
            const dl = liveDownloads?.[wid];
            if (local) {
              const isInstalled = local.installState === 'installed';
              return (
                <OrganizeMemberRow
                  key={local.id}
                  addon={local}
                  namePreference={namePreference}
                  busy={busy}
                  badge={
                    unavailable
                      ? { text: t('organize.memberRemoved'), tone: 'error' }
                      : isInstalled
                        ? { text: t('organize.memberInstalled'), tone: 'primary' }
                        : { text: t('organize.memberMissing'), tone: 'surface' }
                  }
                  metaOverride={!isInstalled ? <span className="md-mono">#{wid}</span> : undefined}
                  liveDownload={dl}
                  onDownloadItem={!unavailable ? onDownloadWorkshopItem : undefined}
                  onSelectAddon={onSelectAddon}
                  onOpenInFileManager={onOpenInFileManager}
                  onToggleSingle={isInstalled ? onToggleSingle : undefined}
                />
              );
            }

            return (
              <div
                key={wid}
                className="l4a-list-row l4a-list-row-dense"
                style={{ cursor: 'default' }}
              >
                <div className="l4a-picker-thumb">
                  <AddonCover compact title={`#${wid}`} />
                </div>
                <div className="l4a-list-main">
                  <span className="md-title-small l4a-truncate">#{wid}</span>
                  <span
                    className="md-body-small md-mono"
                    style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                  >
                    #{wid}
                  </span>
                </div>
                <div className="l4a-list-trailing">
                  <span className="md-pill" data-tone={unavailable ? 'error' : 'surface'}>
                    {unavailable ? t('organize.memberRemoved') : t('organize.memberMissing')}
                  </span>
                  {!unavailable && (
                    <Button
                      variant="tonal"
                      size="sm"
                      disabled={busy || Boolean(dl)}
                      icon={<Download size={13} />}
                      onClick={() => onDownloadWorkshopItem(wid)}
                    >
                      {dl
                        ? dl.cancelling
                          ? t('common.cancelling')
                          : `${dl.percent}%`
                        : t('common.download')}
                    </Button>
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
