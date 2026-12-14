import type { MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { BookmarkPlus, Dices, Plus, RefreshCw } from 'lucide-react';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  GameInstanceStatus,
  LoadoutProfile,
  LoadPriorityState,
  TrackedCollectionRecord,
} from '../../api/ipc';
import type { LiveDownloadState } from '../../state/useAppController';
import { Button, ContextMenu } from '../m3/primitives';
import type { ExternalAddonFilter } from './LibraryView';
import { BundleInspectorSheet } from './organize/BundleInspectorSheet';
import { BundlesTab } from './organize/BundlesTab';
import { CollectionDetailPane } from './organize/CollectionDetailPane';
import { FolderExplorerPane } from './organize/FolderExplorerPane';
import { LoadPriorityPane } from './organize/LoadPriorityPane';
import { OrganizeTreeSidebar } from './organize/OrganizeTreeSidebar';
import { PresetDetailPane } from './organize/PresetDetailPane';
import { getFolderBadgeFromTree, type OrganizeSelection } from './organize/treeHelpers';
import {
  isInteractiveContextTarget,
  useOrganizeContextMenus,
} from './organize/useOrganizeContextMenus';
import { useOrganizeDragDrop } from './organize/useOrganizeDragDrop';
import { useOrganizeState } from './organize/useOrganizeState';

export interface OrganizeViewProps {
  addons: AddonSummary[];
  namePreference?: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  collapseBundles?: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  bundles: BundleRecord[];
  collections: TrackedCollectionRecord[];
  folders: AddonFolder[];
  profiles: LoadoutProfile[];
  loadPriority?: LoadPriorityState;
  gameStatus?: GameInstanceStatus;
  initialSelection?: OrganizeSelection;
  selectionNonce?: number;
  liveDownloads?: Record<string, LiveDownloadState>;
  busy: boolean;
  onRebuildBundles: () => void;
  onCreateBundle: (preselectedIds?: string[]) => void;
  onDeleteBundle: (bundleId: string) => void;
  onToggleBundleLock: (bundleId: string, locked: boolean) => void;
  onTrackCollection: () => void;
  onUntrackCollection: (collectionId: string) => void;
  onImportCollectionToFolder: (collectionId: string) => Promise<AddonFolder | null>;
  onDownloadWorkshopItem: (workshopId: string, title?: string) => void;
  onCreateFolder: (parentId: string | null) => void;
  onEditFolder: (folder: AddonFolder) => void;
  onDeleteFolder: (folder: AddonFolder) => void;
  onManageFolderMembers: (folder: AddonFolder) => void;
  onMoveFolder: (folderId: string, newParentId: string | null) => void;
  onMoveAddonsToFolder: (addonIds: string[], targetFolderId: string | null) => void;
  onOpenMoveToFolderDialog: (addonIds: string[]) => void;
  onToggleFolder: (folderId: string, enabled: boolean) => void;
  onRollRandomFolder: (folderId: string) => Promise<unknown> | void;
  onRollAllRandomFolders: (folderIds: string[]) => void;
  onCreateProfile: () => void;
  onEditProfile: (profile: LoadoutProfile) => void;
  onDeleteProfile: (profileId: string) => void;
  onApplyProfile: (profileId: string) => void;
  onSaveLoadOrder?: (addonIds: string[]) => Promise<boolean>;
  onResetLoadOrder?: () => Promise<boolean>;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onSelectContentTag?: (tag: string) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenFilterInLibrary: (filter: ExternalAddonFilter) => void;
  onCopy: (text: string) => void;
}

export function OrganizeView(props: OrganizeViewProps) {
  const {
    addons,
    namePreference = 'workshop_title',
    useIdiomaticWeaponNames = true,
    collapseBundles = true,
    onToggleCollapseBundles,
    bundles,
    collections,
    folders,
    profiles,
    loadPriority,
    gameStatus,
    initialSelection,
    selectionNonce = 0,
    liveDownloads,
    busy,
  } = props;
  const { t } = useTranslation();
  const state = useOrganizeState({
    addons,
    collapseBundles,
    bundles,
    collections,
    folders,
    profiles,
    loadPriority,
    initialSelection,
    selectionNonce,
    onImportCollectionToFolder: props.onImportCollectionToFolder,
    onSaveLoadOrder: props.onSaveLoadOrder,
  });

  const dnd = useOrganizeDragDrop({
    folders,
    expandedIds: state.expandedIds,
    busy,
    onExpandFolder: state.expandFolder,
    onDropAddonsToFolder: props.onMoveAddonsToFolder,
    onDropFolderToParent: props.onMoveFolder,
  });

  const menus = useOrganizeContextMenus({
    busy,
    effectiveSelection: state.effectiveSelection,
    tree: state.tree,
    addonsByWorkshopId: state.addonsByWorkshopId,
    hiddenAddonIds: state.hiddenAddonIds,
    canSaveLoadOrder: Boolean(props.onSaveLoadOrder),
    handleSelect: state.handleSelect,
    handleImportCollection: state.handleImportCollection,
    handleBoostPriority: state.handleBoostPriority,
    handleDemotePriority: state.handleDemotePriority,
    setInspectedBundleId: state.setInspectedBundleId,
    onCreateFolder: props.onCreateFolder,
    onEditFolder: props.onEditFolder,
    onDeleteFolder: props.onDeleteFolder,
    onManageFolderMembers: props.onManageFolderMembers,
    onToggleFolder: props.onToggleFolder,
    onRollRandomFolder: props.onRollRandomFolder,
    onApplyProfile: props.onApplyProfile,
    onEditProfile: props.onEditProfile,
    onDeleteProfile: props.onDeleteProfile,
    onUntrackCollection: props.onUntrackCollection,
    onBulkToggle: props.onBulkToggle,
    onToggleBundleLock: props.onToggleBundleLock,
    onDeleteBundle: props.onDeleteBundle,
    onOpenMoveToFolderDialog: props.onOpenMoveToFolderDialog,
    onMoveAddonsToFolder: props.onMoveAddonsToFolder,
    onOpenFilterInLibrary: props.onOpenFilterInLibrary,
    onOpenInFileManager: props.onOpenInFileManager,
  });

  const handleSelectWithMenuClose = (next: OrganizeSelection) => {
    menus.setContextMenu(null);
    state.handleSelect(next);
  };

  const handleContentBackgroundContextMenu = (e: ReactMouseEvent<HTMLDivElement>) => {
    if (isInteractiveContextTarget(e.target)) return;
    if (state.effectiveSelection.kind === 'folder') {
      const node = state.tree.byId.get(state.effectiveSelection.id);
      if (node) menus.openFolderContextMenu(e, node);
    } else if (
      state.effectiveSelection.kind === 'all' ||
      state.effectiveSelection.kind === 'unorganized'
    ) {
      menus.openRootFoldersContextMenu(e);
    }
  };

  return (
    <div className="l4a-view">
      <header className="l4a-view-header l4a-organize-header">
        <h1 className="md-headline-small">{t('nav.organize')}</h1>
        <div className="l4a-spacer" />

        {state.effectiveSelection.kind === 'bundles' && (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            icon={<RefreshCw size={14} />}
            onClick={props.onRebuildBundles}
          >
            {t('organize.rebuild')}
          </Button>
        )}
        {state.effectiveSelection.kind === 'preset' && (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            icon={<Plus size={15} />}
            onClick={props.onCreateProfile}
          >
            {t('organize.newProfile')}
          </Button>
        )}
        {state.effectiveSelection.kind === 'collection' && (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            icon={<BookmarkPlus size={15} />}
            onClick={props.onTrackCollection}
          >
            {t('organize.newCollection')}
          </Button>
        )}
        {(state.effectiveSelection.kind === 'all' ||
          state.effectiveSelection.kind === 'unorganized' ||
          state.effectiveSelection.kind === 'folder') &&
          state.randomFolders.length > 0 && (
            <Button
              variant="tonal"
              size="sm"
              disabled={busy}
              icon={<Dices size={15} />}
              onClick={() => props.onRollAllRandomFolders(state.randomFolders.map((f) => f.id))}
            >
              {t('organize.rollAllRandom')}
            </Button>
          )}
      </header>

      <div className="l4a-organize-layout">
        <OrganizeTreeSidebar
          selection={state.effectiveSelection}
          onSelect={handleSelectWithMenuClose}
          tree={state.tree}
          dnd={dnd}
          bundlesCount={state.accessibleBundleEntries.length}
          enabledAddonsCount={state.visibleEnabledAddonsCount}
          loadPriority={loadPriority}
          profiles={profiles}
          collections={collections}
          addonsByWorkshopId={state.addonsByWorkshopId}
          hiddenAddonIds={state.hiddenAddonIds}
          expandedIds={state.expandedIds}
          onToggleExpand={state.toggleExpand}
          busy={busy}
          onCreateFolder={props.onCreateFolder}
          onCreateProfile={props.onCreateProfile}
          onTrackCollection={props.onTrackCollection}
          onFolderContextMenu={menus.openFolderContextMenu}
          onRootFoldersContextMenu={menus.openRootFoldersContextMenu}
          onPresetContextMenu={menus.openPresetContextMenu}
          onCollectionContextMenu={menus.openCollectionContextMenu}
        />

        <div
          className="l4a-organize-content"
          data-organize-scroll-container="true"
          onContextMenu={handleContentBackgroundContextMenu}
        >
          {(state.effectiveSelection.kind === 'all' ||
            state.effectiveSelection.kind === 'unorganized' ||
            state.effectiveSelection.kind === 'folder') && (
            <FolderExplorerPane
              selection={state.effectiveSelection}
              tree={state.tree}
              dnd={dnd}
              addons={addons}
              addonsById={state.addonsById}
              bundles={bundles}
              priorityRankById={state.priorityRankMaps.allRankById}
              hiddenAddonIds={state.hiddenAddonIds}
              namePreference={namePreference}
              collapseBundles={collapseBundles}
              onToggleCollapseBundles={onToggleCollapseBundles}
              query={state.query}
              onQueryChange={state.setQuery}
              busy={busy}
              onSelect={handleSelectWithMenuClose}
              onToggleFolder={props.onToggleFolder}
              onRollFolder={props.onRollRandomFolder}
              onMoveAddonsToFolder={props.onMoveAddonsToFolder}
              onOpenMoveDialog={props.onOpenMoveToFolderDialog}
              onCreateBundle={(ids) => props.onCreateBundle(ids)}
              onBoostPriority={props.onSaveLoadOrder ? state.handleBoostPriority : undefined}
              onDemotePriority={props.onSaveLoadOrder ? state.handleDemotePriority : undefined}
              onToggleSingle={props.onToggleSingle}
              onBulkToggle={props.onBulkToggle}
              onSelectAddon={props.onSelectAddon}
              onInspectBundle={(id) => state.setInspectedBundleId(id)}
              onOpenInFileManager={props.onOpenInFileManager}
              onOpenContextMenu={menus.setContextMenu}
              onFolderContextMenu={menus.openFolderContextMenu}
              onRootContextMenu={menus.openRootFoldersContextMenu}
            />
          )}

          {state.effectiveSelection.kind === 'priority' && (
            <LoadPriorityPane
              addons={addons}
              addonsById={state.addonsById}
              bundles={bundles}
              tree={state.tree}
              loadPriority={loadPriority}
              gameStatus={gameStatus}
              hiddenAddonIds={state.hiddenAddonIds}
              namePreference={namePreference}
              collapseBundles={collapseBundles}
              onToggleCollapseBundles={onToggleCollapseBundles}
              query={state.query}
              onQueryChange={state.setQuery}
              draftOverride={state.priorityDraftOverride}
              onDraftChange={state.setPriorityDraftOverride}
              busy={busy}
              onSaveOrder={props.onSaveLoadOrder ?? (async () => false)}
              onResetOrder={props.onResetLoadOrder ?? (async () => false)}
              onSelect={handleSelectWithMenuClose}
              onSelectAddon={props.onSelectAddon}
              onInspectBundle={(id) => state.setInspectedBundleId(id)}
              onOpenInFileManager={props.onOpenInFileManager}
              onOpenContextMenu={menus.setContextMenu}
            />
          )}

          {state.effectiveSelection.kind === 'bundles' && (
            <BundlesTab
              bundles={bundles}
              visibleEntries={state.visibleBundleEntries}
              getFolderBadge={(bid) =>
                getFolderBadgeFromTree(state.tree, state.tree.bundleToFolderId.get(bid))
              }
              onSelectFolder={(fid) => handleSelectWithMenuClose({ kind: 'folder', id: fid })}
              namePreference={namePreference}
              query={state.query}
              onQueryChange={state.setQuery}
              busy={busy}
              onCreateBundle={props.onCreateBundle}
              onInspectBundle={(id) => state.setInspectedBundleId(id)}
              onToggleBundleLock={props.onToggleBundleLock}
              onBulkToggle={props.onBulkToggle}
              onMoveBundleToFolder={(memberIds) => props.onOpenMoveToFolderDialog(memberIds)}
              onOpenInFileManager={props.onOpenInFileManager}
              onDeleteBundle={props.onDeleteBundle}
              onOpenFilterInLibrary={props.onOpenFilterInLibrary}
              onBundleContextMenu={menus.openBundleContextMenu}
            />
          )}

          {state.effectiveSelection.kind === 'preset' && (
            <PresetDetailPane
              profile={state.selectedProfile}
              addonsById={state.addonsById}
              loadingAddons={state.loadingAddons}
              namePreference={namePreference}
              busy={busy}
              onEditProfile={props.onEditProfile}
              onDeleteProfile={props.onDeleteProfile}
              onApplyProfile={props.onApplyProfile}
              onSelectAddon={props.onSelectAddon}
              onOpenInFileManager={props.onOpenInFileManager}
              onToggleSingle={props.onToggleSingle}
            />
          )}

          {state.effectiveSelection.kind === 'collection' && (
            <CollectionDetailPane
              collection={state.selectedCollection}
              addonsByWorkshopId={state.addonsByWorkshopId}
              namePreference={namePreference}
              liveDownloads={liveDownloads}
              busy={busy}
              onDownloadWorkshopItem={props.onDownloadWorkshopItem}
              onImportToFolder={state.handleImportCollection}
              onOpenFilterInLibrary={props.onOpenFilterInLibrary}
              onUntrackCollection={props.onUntrackCollection}
              onSelectAddon={props.onSelectAddon}
              onOpenInFileManager={props.onOpenInFileManager}
              onToggleSingle={props.onToggleSingle}
            />
          )}
        </div>
      </div>

      {dnd.dragGhostPortal}
      <ContextMenu menu={menus.contextMenu} onClose={() => menus.setContextMenu(null)} />

      <BundleInspectorSheet
        inspectedBundle={state.inspectedBundle}
        addonsById={state.addonsById}
        namePreference={namePreference}
        useIdiomaticWeaponNames={useIdiomaticWeaponNames}
        busy={busy}
        folderBadge={
          state.inspectedBundle
            ? getFolderBadgeFromTree(
                state.tree,
                state.tree.bundleToFolderId.get(state.inspectedBundle.id),
              )
            : null
        }
        onMoveToFolder={props.onOpenMoveToFolderDialog}
        onRemoveFromFolder={(ids) => props.onMoveAddonsToFolder(ids, null)}
        onSelectContentTag={props.onSelectContentTag}
        onClose={() => state.setInspectedBundleId(null)}
        onToggleBundleLock={props.onToggleBundleLock}
        onDeleteBundle={props.onDeleteBundle}
        onBulkToggle={props.onBulkToggle}
        onToggleSingle={props.onToggleSingle}
        onSelectAddon={props.onSelectAddon}
        onOpenInFileManager={props.onOpenInFileManager}
        onOpenFilterInLibrary={props.onOpenFilterInLibrary}
        onCopy={props.onCopy}
      />
    </div>
  );
}
