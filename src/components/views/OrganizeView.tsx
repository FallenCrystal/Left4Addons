import { useCallback, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { BookmarkPlus, Dices, Plus, RefreshCw, Search, X } from 'lucide-react';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  LoadoutProfile,
  TrackedCollectionRecord,
} from '../../api/ipc';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../state/useAppController';
import {
  getAddonSearchRedaction,
  resolveLibraryAddonCardFilter,
} from '../../utils/contentFilter';
import { matchesAddonSearch } from '../../utils/format';
import { Button, IconButton } from '../m3/primitives';
import type { ExternalAddonFilter } from './LibraryView';
import { BundleInspectorSheet } from './organize/BundleInspectorSheet';
import { BundlesTab } from './organize/BundlesTab';
import { CollectionDetailPane } from './organize/CollectionDetailPane';
import { FolderExplorerPane } from './organize/FolderExplorerPane';
import { OrganizeTreeSidebar } from './organize/OrganizeTreeSidebar';
import { PresetDetailPane } from './organize/PresetDetailPane';
import { buildFolderTree, type OrganizeSelection } from './organize/treeHelpers';
import { useOrganizeDragDrop } from './organize/useOrganizeDragDrop';

export interface OrganizeViewProps {
  addons: AddonSummary[];
  namePreference?: AddonNamePreference;
  collapseBundles?: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  bundles: BundleRecord[];
  collections: TrackedCollectionRecord[];
  folders: AddonFolder[];
  profiles: LoadoutProfile[];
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
  onToggleAddonsInFolder: (folderId: string, addonIds: string[], enabled: boolean) => void;
  onRollRandomFolder: (folderId: string) => void;
  onCreateProfile: () => void;
  onEditProfile: (profile: LoadoutProfile) => void;
  onDeleteProfile: (profileId: string) => void;
  onApplyProfile: (profileId: string) => void;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenFilterInLibrary: (filter: ExternalAddonFilter) => void;
  onCopy: (text: string) => void;
}

export function OrganizeView({
  addons,
  namePreference = 'workshop_title',
  collapseBundles = true,
  onToggleCollapseBundles,
  bundles,
  collections,
  folders,
  profiles,
  liveDownloads,
  busy,
  onRebuildBundles,
  onCreateBundle,
  onDeleteBundle,
  onToggleBundleLock,
  onTrackCollection,
  onUntrackCollection,
  onImportCollectionToFolder,
  onDownloadWorkshopItem,
  onCreateFolder,
  onEditFolder,
  onDeleteFolder,
  onManageFolderMembers,
  onMoveFolder,
  onMoveAddonsToFolder,
  onOpenMoveToFolderDialog,
  onToggleFolder,
  onToggleAddonsInFolder,
  onRollRandomFolder,
  onCreateProfile,
  onEditProfile,
  onDeleteProfile,
  onApplyProfile,
  onBulkToggle,
  onToggleSingle,
  onSelectAddon,
  onOpenInFileManager,
  onOpenFilterInLibrary,
  onCopy,
}: OrganizeViewProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const [selection, setSelection] = useState<OrganizeSelection>({ kind: 'all' });
  const [query, setQuery] = useState('');
  const [inspectedBundleId, setInspectedBundleId] = useState<string | null>(null);
  const [collapsedIds, setCollapsedIds] = useState<Set<string>>(() => new Set());

  const addonsById = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) map.set(a.id, a);
    return map;
  }, [addons]);

  const addonsByWorkshopId = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) {
      if (a.workshopId) map.set(a.workshopId, a);
    }
    return map;
  }, [addons]);

  const loadingAddons = useMemo(
    () => addons.filter((a) => a.installState === 'installed' && a.primaryDir === 'loading'),
    [addons],
  );

  const hiddenAddonIds = useMemo(() => {
    const hidden = new Set<string>();
    if (!filterCtx.filterConfig.enabled || !filterCtx.filterConfig.applyToLibrary) {
      return hidden;
    }
    for (const a of addons) {
      if (resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard) {
        hidden.add(a.id);
      }
    }
    return hidden;
  }, [addons, filterCtx]);

  const tree = useMemo(
    () => buildFolderTree(folders, addons, addonsById, bundles, collapseBundles, hiddenAddonIds),
    [folders, addons, addonsById, bundles, collapseBundles, hiddenAddonIds],
  );

  const expandedIds = useMemo(() => {
    const next = new Set<string>();
    for (const f of folders) {
      if (!collapsedIds.has(f.id)) next.add(f.id);
    }
    return next;
  }, [folders, collapsedIds]);

  const toggleExpand = useCallback((folderId: string) => {
    setCollapsedIds((prev) => {
      const next = new Set(prev);
      if (next.has(folderId)) next.delete(folderId);
      else next.add(folderId);
      return next;
    });
  }, []);

  const expandFolder = useCallback((folderId: string) => {
    setCollapsedIds((prev) => {
      if (!prev.has(folderId)) return prev;
      const next = new Set(prev);
      next.delete(folderId);
      return next;
    });
  }, []);

  const dnd = useOrganizeDragDrop({
    folders,
    expandedIds,
    busy,
    onExpandFolder: expandFolder,
    onDropAddonsToFolder: onMoveAddonsToFolder,
    onDropFolderToParent: onMoveFolder,
  });

  const effectiveSelection = useMemo<OrganizeSelection>(() => {
    if (selection.kind === 'folder' && !tree.byId.has(selection.id)) {
      return { kind: 'all' };
    }
    if (selection.kind === 'preset' && !profiles.some((p) => p.id === selection.id)) {
      return { kind: 'all' };
    }
    if (
      selection.kind === 'collection' &&
      !collections.some((c) => c.collectionId === selection.id)
    ) {
      return { kind: 'all' };
    }
    return selection;
  }, [selection, tree.byId, profiles, collections]);

  const accessibleBundles = useMemo(
    () =>
      bundles.filter((b) => {
        const members = b.memberAddonIds
          .map((id) => addonsById.get(id))
          .filter((a): a is AddonSummary => Boolean(a));
        if (members.length === 0) return true;
        return members.some((m) => !resolveLibraryAddonCardFilter(m, filterCtx).hiddenCard);
      }),
    [bundles, addonsById, filterCtx],
  );

  const needle = query.trim().toLowerCase();
  const filteredBundles = useMemo(() => {
    if (!needle) return accessibleBundles;
    return accessibleBundles.filter((b) => {
      const visibleMembers = b.memberAddonIds
        .map((id) => addonsById.get(id))
        .filter(
          (a): a is AddonSummary =>
            Boolean(a) && !resolveLibraryAddonCardFilter(a!, filterCtx).hiddenCard,
        );
      const allRedacted =
        visibleMembers.length > 0 &&
        visibleMembers.every((m) => getAddonSearchRedaction(m, filterCtx).redactTitle);
      if (!allRedacted && b.name.toLowerCase().includes(needle)) return true;
      return visibleMembers.some((addon) =>
        matchesAddonSearch(addon, needle, getAddonSearchRedaction(addon, filterCtx)),
      );
    });
  }, [accessibleBundles, needle, addonsById, filterCtx]);

  const bundleFolderLabels = useMemo(() => {
    const map = new Map<string, string>();
    for (const b of bundles) {
      const fid = tree.bundleToFolderId.get(b.id);
      const node = fid ? tree.byId.get(fid) : null;
      if (node) {
        map.set(b.id, node.path.map((p) => p.name).join(' / '));
      }
    }
    return map;
  }, [bundles, tree]);

  const randomFolders = useMemo(
    () =>
      folders.filter((f) => {
        if (f.mode !== 'single_random') return false;
        const node = tree.byId.get(f.id);
        return Boolean(node && node.subtreeLoading.length > 0);
      }),
    [folders, tree.byId],
  );

  const inspectedBundle = inspectedBundleId
    ? (accessibleBundles.find((b) => b.id === inspectedBundleId) ?? null)
    : null;
  const selectedProfile =
    effectiveSelection.kind === 'preset'
      ? (profiles.find((p) => p.id === effectiveSelection.id) ?? null)
      : null;
  const selectedCollection =
    effectiveSelection.kind === 'collection'
      ? (collections.find((c) => c.collectionId === effectiveSelection.id) ?? null)
      : null;

  const visibleAddonsCount = addons.length - hiddenAddonIds.size;

  const handleRollAllRandom = async () => {
    for (const f of randomFolders) {
      await onRollRandomFolder(f.id);
    }
  };

  return (
    <div className="l4a-view">
      <header className="l4a-view-header">
        <h1 className="md-headline-small">{t('nav.organize')}</h1>
        <div className="md-search-bar" style={{ maxWidth: 380, height: 40, minWidth: 180 }}>
          <Search
            size={16}
            style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
          />
          <input
            className="md-search-input"
            style={{ fontSize: 13.5 }}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t('organize.searchPlaceholder')}
            aria-label={t('common.search')}
          />
          {query && (
            <IconButton size="sm" label={t('common.clear')} onClick={() => setQuery('')}>
              <X size={14} />
            </IconButton>
          )}
        </div>
        <div className="l4a-spacer" />

        {effectiveSelection.kind === 'bundles' && (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            icon={<RefreshCw size={14} />}
            onClick={onRebuildBundles}
          >
            {t('organize.rebuild')}
          </Button>
        )}

        {effectiveSelection.kind === 'preset' && (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            icon={<Plus size={15} />}
            onClick={onCreateProfile}
          >
            {t('organize.newProfile')}
          </Button>
        )}

        {effectiveSelection.kind === 'collection' && (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            icon={<BookmarkPlus size={15} />}
            onClick={onTrackCollection}
          >
            {t('organize.newCollection')}
          </Button>
        )}

        {(effectiveSelection.kind === 'all' ||
          effectiveSelection.kind === 'unorganized' ||
          effectiveSelection.kind === 'folder') &&
          randomFolders.length > 0 && (
            <Button
              variant="tonal"
              size="sm"
              disabled={busy}
              icon={<Dices size={15} />}
              onClick={() => void handleRollAllRandom()}
            >
              {t('organize.rollAllRandom')}
            </Button>
          )}
      </header>

      <div className="l4a-organize-layout">
        <OrganizeTreeSidebar
          selection={effectiveSelection}
          onSelect={setSelection}
          tree={tree}
          dnd={dnd}
          totalAddonsCount={visibleAddonsCount}
          bundlesCount={accessibleBundles.length}
          profiles={profiles}
          collections={collections}
          addonsByWorkshopId={addonsByWorkshopId}
          expandedIds={expandedIds}
          onToggleExpand={toggleExpand}
          busy={busy}
          onCreateFolder={onCreateFolder}
          onRollFolder={onRollRandomFolder}
          onCreateProfile={onCreateProfile}
          onApplyProfile={onApplyProfile}
          onTrackCollection={onTrackCollection}
        />

        <div className="l4a-organize-content">
          {(effectiveSelection.kind === 'all' ||
            effectiveSelection.kind === 'unorganized' ||
            effectiveSelection.kind === 'folder') && (
            <FolderExplorerPane
              selection={effectiveSelection}
              tree={tree}
              dnd={dnd}
              addons={addons}
              addonsById={addonsById}
              bundles={bundles}
              namePreference={namePreference}
              collapseBundles={collapseBundles}
              onToggleCollapseBundles={onToggleCollapseBundles}
              query={query}
              liveDownloads={liveDownloads}
              busy={busy}
              onSelect={setSelection}
              onCreateFolder={onCreateFolder}
              onEditFolder={onEditFolder}
              onDeleteFolder={onDeleteFolder}
              onManageMembers={onManageFolderMembers}
              onToggleFolder={onToggleFolder}
              onToggleInFolder={onToggleAddonsInFolder}
              onRollFolder={onRollRandomFolder}
              onMoveAddonsToFolder={onMoveAddonsToFolder}
              onOpenMoveDialog={onOpenMoveToFolderDialog}
              onCreateBundle={(ids) => onCreateBundle(ids)}
              onToggleSingle={onToggleSingle}
              onBulkToggle={onBulkToggle}
              onSelectAddon={onSelectAddon}
              onInspectBundle={(id) => setInspectedBundleId(id)}
              onOpenInFileManager={onOpenInFileManager}
              onOpenFilterInLibrary={onOpenFilterInLibrary}
            />
          )}

          {effectiveSelection.kind === 'bundles' && (
            <BundlesTab
              bundles={bundles}
              filteredBundles={filteredBundles}
              addonsById={addonsById}
              bundleFolderLabels={bundleFolderLabels}
              namePreference={namePreference}
              busy={busy}
              onCreateBundle={onCreateBundle}
              onInspectBundle={(id) => setInspectedBundleId(id)}
              onToggleBundleLock={onToggleBundleLock}
              onBulkToggle={onBulkToggle}
              onMoveBundleToFolder={(memberIds) => onOpenMoveToFolderDialog(memberIds)}
              onOpenInFileManager={onOpenInFileManager}
              onDeleteBundle={onDeleteBundle}
              onOpenFilterInLibrary={onOpenFilterInLibrary}
            />
          )}

          {effectiveSelection.kind === 'preset' && (
            <PresetDetailPane
              profile={selectedProfile}
              addonsById={addonsById}
              loadingAddons={loadingAddons}
              namePreference={namePreference}
              busy={busy}
              onEditProfile={onEditProfile}
              onDeleteProfile={onDeleteProfile}
              onApplyProfile={onApplyProfile}
              onSelectAddon={onSelectAddon}
              onOpenInFileManager={onOpenInFileManager}
              onToggleSingle={onToggleSingle}
            />
          )}

          {effectiveSelection.kind === 'collection' && (
            <CollectionDetailPane
              collection={selectedCollection}
              addonsByWorkshopId={addonsByWorkshopId}
              namePreference={namePreference}
              liveDownloads={liveDownloads}
              busy={busy}
              onDownloadWorkshopItem={onDownloadWorkshopItem}
              onImportToFolder={(cid) => {
                void onImportCollectionToFolder(cid).then((created) => {
                  if (created) {
                    setSelection({ kind: 'folder', id: created.id });
                  }
                });
              }}
              onOpenFilterInLibrary={onOpenFilterInLibrary}
              onUntrackCollection={onUntrackCollection}
              onSelectAddon={onSelectAddon}
              onOpenInFileManager={onOpenInFileManager}
              onToggleSingle={onToggleSingle}
            />
          )}
        </div>
      </div>

      {dnd.dragGhostPortal}

      <BundleInspectorSheet
        inspectedBundle={inspectedBundle}
        addonsById={addonsById}
        namePreference={namePreference}
        busy={busy}
        folderBadge={(() => {
          if (!inspectedBundle) return null;
          const fid = tree.bundleToFolderId.get(inspectedBundle.id);
          const node = fid ? tree.byId.get(fid) : null;
          if (!node) return null;
          return {
            id: node.folder.id,
            pathLabel: node.path.map((p) => p.name).join(' / '),
            mode: node.folder.mode,
            color: node.folder.color,
          };
        })()}
        onMoveToFolder={onOpenMoveToFolderDialog}
        onRemoveFromFolder={(ids) => onMoveAddonsToFolder(ids, null)}
        onClose={() => setInspectedBundleId(null)}
        onToggleBundleLock={onToggleBundleLock}
        onDeleteBundle={onDeleteBundle}
        onBulkToggle={onBulkToggle}
        onToggleSingle={onToggleSingle}
        onSelectAddon={onSelectAddon}
        onOpenInFileManager={onOpenInFileManager}
        onOpenFilterInLibrary={onOpenFilterInLibrary}
        onCopy={onCopy}
      />
    </div>
  );
}
