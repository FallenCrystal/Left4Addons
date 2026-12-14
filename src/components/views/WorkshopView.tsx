import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronLeft, ChevronRight, ExternalLink, RefreshCw, Settings, Store } from 'lucide-react';
import type {
  AddonSummary,
  DependencyCheckResult,
  SearchQuery,
  SearchResponse,
  TrackedCollectionRecord,
  WorkshopFileType,
  WorkshopItemRecord,
} from '../../api/ipc';
import type { LiveDownloadState } from '../../state/useAppController';
import { useWorkshopDependencyCheck } from '../m3/useWorkshopDependencyCheck';
import { Button, EmptyState, IconButton, LoadingIndicator } from '../m3/primitives';
import { MissingSubscriptionsDialog } from './workshop/MissingSubscriptionsDialog';
import { WorkshopCard } from './workshop/WorkshopCard';
import { WorkshopDetailSheet } from './workshop/WorkshopDetailSheet';
import { WorkshopToolbar } from './workshop/WorkshopToolbar';
import { useWorkshopFilterSync, useWorkshopSearch } from './workshop/useWorkshopSearch';

export interface WorkshopViewProps {
  addons: AddonSummary[];
  collections: TrackedCollectionRecord[];
  liveDownloads: Record<string, LiveDownloadState>;
  busy?: boolean;
  onSearch: (query: SearchQuery) => Promise<SearchResponse>;
  onCheckDependencies?: (
    workshopId: string,
    options?: { silent?: boolean },
  ) => Promise<DependencyCheckResult | null>;
  onImportSubscribed: () => Promise<string[] | null>;
  onDownload: (workshopId: string, title?: string) => Promise<AddonSummary | null>;
  onUpdate: (workshopId: string, title?: string) => Promise<AddonSummary | null>;
  onCancelDownload: (workshopId: string) => void;
  onTrackCollection: (
    collectionId: string,
    autoSync: boolean,
  ) => Promise<TrackedCollectionRecord | null>;
  onOpenSourcesSettings: () => void;
  onOpenExternal: (url: string) => void;
  onNotify: (msg: string) => void;
}

export function WorkshopView({
  addons,
  collections,
  liveDownloads,
  busy = false,
  onSearch,
  onCheckDependencies,
  onImportSubscribed,
  onDownload,
  onUpdate,
  onCancelDownload,
  onTrackCollection,
  onOpenSourcesSettings,
  onOpenExternal,
  onNotify,
}: WorkshopViewProps) {
  const { t } = useTranslation();
  const [trackingCollectionIds, setTrackingCollectionIds] = useState<Set<string>>(() => new Set());
  const [activeItem, setActiveItem] = useState<WorkshopItemRecord | null>(null);
  const [missingSubs, setMissingSubs] = useState<string[] | null>(null);

  const search = useWorkshopSearch(onSearch);

  const activeWorkshopId = activeItem?.workshopId ?? null;
  const activeCanCheckDeps = Boolean(
    activeItem &&
      activeItem.fileType === 'item' &&
      activeItem.status !== 'removed' &&
      activeItem.status !== 'private_or_unavailable',
  );
  const depCheck = useWorkshopDependencyCheck({
    workshopId: activeWorkshopId,
    canAutoCheck: activeCanCheckDeps,
    fallbackDependencies: activeItem?.dependencies,
    onCheckDependencies,
  });

  const localByWorkshopId = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) {
      if (a.workshopId) map.set(a.workshopId, a);
    }
    return map;
  }, [addons]);

  const trackedIds = useMemo(
    () => new Set(collections.map((c) => c.collectionId)),
    [collections],
  );

  const {
    showingFilteredCards,
    setShowingFilteredCards,
    displayedItems,
    visibleItems,
    filteredOutCount,
  } = useWorkshopFilterSync({
    response: search.response,
    searchParams: search.searchParams,
    activeItem,
    effectiveActiveDependencies: depCheck.effectiveDependencies,
    localByWorkshopId,
  });

  const handleTrackCollection = async (collectionId: string) => {
    if (trackingCollectionIds.has(collectionId)) return;
    setTrackingCollectionIds((prev) => {
      const next = new Set(prev);
      next.add(collectionId);
      return next;
    });
    try {
      await onTrackCollection(collectionId, true);
    } finally {
      setTrackingCollectionIds((prev) => {
        if (!prev.has(collectionId)) return prev;
        const next = new Set(prev);
        next.delete(collectionId);
        return next;
      });
    }
  };

  const handleImportSubscribed = async () => {
    const ids = await onImportSubscribed();
    if (!ids) return;
    const missing = ids.filter((id) => localByWorkshopId.get(id)?.installState !== 'installed');
    if (missing.length === 0) {
      onNotify(t('workshop.subscribedUpToDate'));
    } else {
      setMissingSubs(missing);
    }
  };

  const displayedFileType: WorkshopFileType =
    !search.loading && search.searchParams.untypedDirect && displayedItems.length === 1
      ? displayedItems[0].fileType
      : search.searchParams.fileType;

  return (
    <div className="l4a-view">
      <WorkshopToolbar
        draftQuery={search.draftQuery}
        onDraftQueryChange={search.setDraftQuery}
        onSubmitQuery={search.submitQuery}
        onClearQuery={search.clearQuery}
        sort={search.searchParams.sort}
        onSortChange={search.setSort}
        displayedFileType={displayedFileType}
        onFileTypeChange={search.setFileType}
        searchSource={search.searchParams.searchSource}
        onSearchSourceChange={search.setSearchSource}
        selectedTag={search.searchParams.tag}
        onTagChange={search.setTag}
        filteredOutCount={filteredOutCount}
        showingFilteredCards={showingFilteredCards}
        onToggleShowingFilteredCards={() => setShowingFilteredCards((v) => !v)}
        onHideFilteredCards={() => setShowingFilteredCards(false)}
        loading={search.loading}
        response={search.response}
        onImportSubscribed={() => void handleImportSubscribed()}
      />

      <div className="l4a-view-scroll">
        {search.loading && (!search.response || search.response.items.length === 0) ? (
          <div className="l4a-loading-center">
            <LoadingIndicator size="lg" contained label={t('common.search')} />
          </div>
        ) : search.searchError ? (
          <EmptyState
            icon={<Store size={26} />}
            title={
              search.searchError.unsupported
                ? search.malformedDirectSubmitted
                  ? t('toast.invalidWorkshopId')
                  : t('workshop.searchUnavailable')
                : t('workshop.searchFailed')
            }
            description={
              search.searchError.unsupported
                ? t('workshop.searchUnavailableDesc')
                : search.searchError.message
            }
            action={
              <div className="l4a-row-wrap">
                {!search.searchError.unsupported && (
                  <Button
                    variant="filled"
                    icon={<RefreshCw size={15} />}
                    onClick={search.retrySearch}
                  >
                    {t('common.retry')}
                  </Button>
                )}
                {!search.searchError.unsupported && search.searchParams.searchSource === 'steam' && (
                  <Button
                    variant="tonal"
                    onClick={() => search.setSearchSource('catalog')}
                  >
                    {t('workshop.switchToCatalog')}
                  </Button>
                )}
                <Button
                  variant="tonal"
                  icon={<Settings size={15} />}
                  onClick={onOpenSourcesSettings}
                >
                  {t('workshop.configureSources')}
                </Button>
                <Button
                  variant="outlined"
                  icon={<ExternalLink size={15} />}
                  onClick={() =>
                    onOpenExternal('https://steamcommunity.com/app/550/workshop/')
                  }
                >
                  {t('detail.openWeb')}
                </Button>
              </div>
            }
          />
        ) : (
          <>
            {!search.response || visibleItems.length === 0 ? (
              !search.loading && <EmptyState icon={<Store size={26} />} title={t('common.noResults')} />
            ) : (
              <div className="l4a-grid">
                {visibleItems.map((item) => (
                  <WorkshopCard
                    key={item.workshopId}
                    item={item}
                    local={localByWorkshopId.get(item.workshopId)}
                    dl={liveDownloads[item.workshopId]}
                    isTracked={item.fileType === 'collection' && trackedIds.has(item.workshopId)}
                    isTracking={trackingCollectionIds.has(item.workshopId)}
                    busy={busy}
                    showingFilteredCards={showingFilteredCards}
                    onSelect={setActiveItem}
                    onDownload={(wid, title) => void onDownload(wid, title)}
                    onUpdate={(wid, title) => void onUpdate(wid, title)}
                    onCancelDownload={onCancelDownload}
                    onTrackCollection={(cid) => void handleTrackCollection(cid)}
                  />
                ))}
              </div>
            )}

            {search.response && (search.totalPages > 1 || search.searchParams.page > 1) && (
              <div
                className="l4a-row-wrap"
                style={{ justifyContent: 'center', marginTop: 20, gap: 12 }}
              >
                <IconButton
                  variant="outlined"
                  label={t('common.previous')}
                  disabled={search.loading || search.searchParams.page <= 1}
                  onClick={() => search.setPage(Math.max(1, search.searchParams.page - 1))}
                >
                  <ChevronLeft size={18} />
                </IconButton>
                <span className="md-label-large">
                  {t('workshop.page', { page: search.displayPage, total: search.totalPages })}
                </span>
                <IconButton
                  variant="outlined"
                  label={t('common.next')}
                  disabled={search.loading || search.searchParams.page >= search.totalPages}
                  onClick={() =>
                    search.setPage(Math.min(search.totalPages, search.searchParams.page + 1))
                  }
                >
                  <ChevronRight size={18} />
                </IconButton>
              </div>
            )}
          </>
        )}
      </div>

      <WorkshopDetailSheet
        activeItem={activeItem}
        localByWorkshopId={localByWorkshopId}
        trackedIds={trackedIds}
        trackingCollectionIds={trackingCollectionIds}
        liveDownloads={liveDownloads}
        busy={busy}
        showingFilteredCards={showingFilteredCards}
        depCheck={depCheck}
        canCheckDeps={activeCanCheckDeps}
        hasCheckDependenciesHandler={Boolean(onCheckDependencies)}
        onClose={() => setActiveItem(null)}
        onOpenExternal={onOpenExternal}
        onDownload={(wid, title) => void onDownload(wid, title)}
        onUpdate={(wid, title) => void onUpdate(wid, title)}
        onCancelDownload={onCancelDownload}
        onTrackCollection={(cid) => void handleTrackCollection(cid)}
      />

      <MissingSubscriptionsDialog
        missingSubs={missingSubs}
        liveDownloads={liveDownloads}
        onClose={() => setMissingSubs(null)}
        onDownload={(wid) => void onDownload(wid)}
      />
    </div>
  );
}
