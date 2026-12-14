import { useTranslation } from 'react-i18next';
import { Package } from 'lucide-react';
import type {
  AddonDirType,
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  LoadPriorityState,
} from '../../api/ipc';
import type { LiveDownloadState } from '../../state/useAppController';
import { Button, EmptyState } from '../m3/primitives';
import { BundleDetailSheet } from './library/BundleDetailSheet';
import type { ExternalAddonFilter, LibraryScope, LibrarySort } from './library/helpers';
import { LibraryBatchBar } from './library/LibraryBatchBar';
import { LibraryGrid } from './library/LibraryGrid';
import { LibraryList } from './library/LibraryList';
import { LibraryToolbar } from './library/LibraryToolbar';
import { useLibraryViewState } from './library/useLibraryViewState';

export type { ExternalAddonFilter, LibraryScope, LibrarySort };

export interface LibraryViewProps {
  addons: AddonSummary[];
  bundles: BundleRecord[];
  folders?: AddonFolder[];
  loadPriority?: LoadPriorityState;
  namePreference?: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  requestedContentTag?: { tag: string; nonce: number } | null;
  collapseBundles?: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  liveDownloads: Record<string, LiveDownloadState>;
  externalFilter: ExternalAddonFilter | null;
  onClearExternalFilter: () => void;
  busy: boolean;
  syncing: boolean;
  onSync: () => void;
  onScan: () => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onBatchToggle: (addonIds: string[], enabled: boolean) => void;
  onBatchMove: (addonIds: string[], targetDir: AddonDirType) => void;
  onBatchRename: (addonIds: string[]) => void;
  onBatchMoveToFolder: (addonIds: string[]) => void;
  onBatchRemoveFromFolder?: (addonIds: string[]) => void;
  onBatchCreateBundle: (addonIds: string[]) => void;
  onBatchDelete: (addons: AddonSummary[]) => void;
  onDownloadItem: (workshopId: string, title?: string) => void;
  onUpdateItem: (workshopId: string, title?: string) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenFolderInOrganize?: (folderId: string) => void;
  onCopy: (text: string) => void;
}

export function LibraryView({
  addons,
  bundles,
  folders = [],
  loadPriority,
  namePreference = 'workshop_title',
  useIdiomaticWeaponNames = true,
  requestedContentTag = null,
  collapseBundles = true,
  onToggleCollapseBundles,
  liveDownloads,
  externalFilter,
  onClearExternalFilter,
  busy,
  syncing,
  onSync,
  onScan,
  onSelectAddon,
  onToggleSingle,
  onBatchToggle,
  onBatchMove,
  onBatchRename,
  onBatchMoveToFolder,
  onBatchRemoveFromFolder,
  onBatchCreateBundle,
  onBatchDelete,
  onDownloadItem,
  onUpdateItem,
  onOpenInFileManager,
  onOpenFolderInOrganize,
  onCopy,
}: LibraryViewProps) {
  const { t } = useTranslation();
  const state = useLibraryViewState({
    addons,
    bundles,
    folders,
    loadPriority,
    namePreference,
    useIdiomaticWeaponNames,
    requestedContentTag,
    collapseBundles,
    externalFilter,
    onClearExternalFilter,
  });

  const sharedItemsProps = {
    displayItems: state.displayItems,
    namePreference,
    useIdiomaticWeaponNames,
    validSelectedIds: state.validSelectedIds,
    batchMode: state.batchMode,
    liveDownloads,
    busy,
    forceShowHiddenCards: state.showingFilteredCards,
    activeContentTag: state.effectiveContentTag !== 'All' ? state.effectiveContentTag : undefined,
    getFolderBadge: state.getFolderBadge,
    onOpenFolder: onOpenFolderInOrganize,
    getPriorityRank: state.getPriorityRank,
    onSelectContentTag: state.handleSelectContentTag,
    onToggleSelect: state.toggleSelect,
    onToggleSelectMany: state.toggleSelectMany,
    onSelectAddon,
    onInspectBundle: state.handleInspectBundle,
    onToggleSingle,
    onBatchToggle,
    onDownloadItem,
    onOpenInFileManager,
  };

  return (
    <div className="l4a-view">
      <LibraryToolbar
        query={state.query}
        onQueryChange={state.setQuery}
        sortBy={state.sortBy}
        onSortChange={state.setSortBy}
        layout={state.layout}
        onToggleLayout={state.toggleLayout}
        showBatchBar={state.showBatchBar}
        onToggleBatch={state.toggleBatch}
        syncing={syncing}
        onSync={onSync}
        scope={state.effectiveScope}
        onScopeChange={state.setScope}
        counts={state.counts}
        hasCategories={state.availableCategories.length > 0}
        effectiveCategory={state.effectiveCategory}
        categoryOptions={state.categoryOptions}
        onCategoryChange={state.setCategory}
        hasContentTags={state.availableContentTags.length > 0}
        effectiveContentTag={state.effectiveContentTag}
        contentTagOptions={state.contentTagOptions}
        onContentTagChange={state.setContentTag}
        hasCollapsibleBundles={state.hasCollapsibleBundles}
        collapseBundles={collapseBundles}
        onToggleCollapseBundles={onToggleCollapseBundles}
        externalFilter={externalFilter}
        onClearExternalFilter={onClearExternalFilter}
        filteredOutCount={state.filteredOutCount}
        showingFilteredCards={state.showingFilteredCards}
        onToggleShowFilteredCards={state.toggleShowFilteredCards}
      />

      {state.showBatchBar && (
        <LibraryBatchBar
          visibleSelectedAddons={state.visibleSelectedAddons}
          visibleSelectedIds={state.visibleSelectedIds}
          hiddenSelectedCount={state.hiddenSelectedCount}
          namePreference={namePreference}
          busy={busy}
          onKeepOnlyVisibleSelection={state.keepOnlyVisibleSelection}
          onSelectAllVisible={state.selectAllVisible}
          onClearSelection={state.clearSelection}
          onBatchToggle={onBatchToggle}
          onBatchMove={onBatchMove}
          onBatchRename={onBatchRename}
          onBatchMoveToFolder={onBatchMoveToFolder}
          onBatchCreateBundle={onBatchCreateBundle}
          onBatchDelete={onBatchDelete}
          onDownloadItem={onDownloadItem}
          onUpdateItem={onUpdateItem}
        />
      )}

      <div className="l4a-view-scroll">
        {state.displayItems.length === 0 ? (
          <EmptyState
            icon={<Package size={26} />}
            title={addons.length === 0 ? t('common.empty') : t('common.noResults')}
            action={
              addons.length === 0 ? (
                <Button variant="filled" onClick={onScan}>
                  {t('nav.scan')}
                </Button>
              ) : undefined
            }
          />
        ) : state.layout === 'grid' ? (
          <LibraryGrid {...sharedItemsProps} showBatchBar={state.showBatchBar} />
        ) : (
          <LibraryList {...sharedItemsProps} />
        )}
      </div>

      <BundleDetailSheet
        bundle={state.inspectedBundle}
        forceShowHiddenCards={state.showingFilteredCards}
        folderBadge={state.inspectedBundleFolderBadge}
        onMoveToFolder={onBatchMoveToFolder}
        onRemoveFromFolder={onBatchRemoveFromFolder}
        onSelectContentTag={state.handleApplyContentTag}
        addonsById={state.addonsById}
        namePreference={namePreference}
        useIdiomaticWeaponNames={useIdiomaticWeaponNames}
        liveDownloads={liveDownloads}
        busy={busy}
        bundleTab={state.bundleTab}
        onBundleTabChange={state.setBundleTab}
        onClose={state.closeInspectedBundle}
        onSelectAddon={onSelectAddon}
        onToggleSingle={onToggleSingle}
        onBatchToggle={onBatchToggle}
        onBatchRename={onBatchRename}
        onBatchMove={onBatchMove}
        onBatchDelete={onBatchDelete}
        onDownloadItem={onDownloadItem}
        onOpenInFileManager={onOpenInFileManager}
        onCopy={onCopy}
      />
    </div>
  );
}
