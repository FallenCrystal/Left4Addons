import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import {
  BookmarkPlus,
  Dices,
  ExternalLink,
  FolderOpen,
  FolderPlus,
  Pencil,
  Play,
  Plus,
  Power,
  PowerOff,
  RefreshCw,
  Trash2,
} from 'lucide-react';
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
import {
  Button,
  ContextMenu,
  type ContextMenuEntry,
  type ContextMenuState,
} from '../m3/primitives';
import type { ExternalAddonFilter } from './LibraryView';
import { BundleInspectorSheet } from './organize/BundleInspectorSheet';
import { BundlesTab, type BundleViewEntry } from './organize/BundlesTab';
import { CollectionDetailPane } from './organize/CollectionDetailPane';
import { FolderExplorerPane } from './organize/FolderExplorerPane';
import { OrganizeTreeSidebar } from './organize/OrganizeTreeSidebar';
import { PresetDetailPane } from './organize/PresetDetailPane';
import {
  buildFolderTree,
  getFolderBadgeFromTree,
  type FolderTreeNode,
  type OrganizeSelection,
} from './organize/treeHelpers';
import { useOrganizeDragDrop } from './organize/useOrganizeDragDrop';

function isInteractiveContextTarget(target: EventTarget | null): boolean {
  return (
    target instanceof Element &&
    Boolean(
      target.closest(
        'input, textarea, select, [contenteditable="true"], .selectable, button, a[href], [role="listbox"], [role="combobox"], [role="menu"]',
      ),
    )
  );
}

function collectAncestorIds(
  folders: readonly AddonFolder[],
  folderId: string | null | undefined,
): Set<string> {
  const expanded = new Set<string>();
  if (!folderId) return expanded;
  const byId = new Map(folders.map((f) => [f.id, f]));
  let curr = byId.get(folderId)?.parentId ?? null;
  const seen = new Set<string>([folderId]);
  while (curr && !seen.has(curr)) {
    seen.add(curr);
    expanded.add(curr);
    curr = byId.get(curr)?.parentId ?? null;
  }
  return expanded;
}

export interface OrganizeViewProps {
  addons: AddonSummary[];
  namePreference?: AddonNamePreference;
  collapseBundles?: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  bundles: BundleRecord[];
  collections: TrackedCollectionRecord[];
  folders: AddonFolder[];
  profiles: LoadoutProfile[];
  initialFolderId?: string | null;
  onConsumeInitialFolder?: () => void;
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
  onRollRandomFolder: (folderId: string) => Promise<unknown> | void;
  onRollAllRandomFolders?: (folderIds: string[]) => void;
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
  initialFolderId = null,
  onConsumeInitialFolder,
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
  onRollAllRandomFolders,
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
  const [selection, setSelection] = useState<OrganizeSelection>(() =>
    initialFolderId ? { kind: 'folder', id: initialFolderId } : { kind: 'all' },
  );
  const [query, setQuery] = useState('');
  const [inspectedBundleId, setInspectedBundleId] = useState<string | null>(null);
  // Start collapsed by default: only expand individual branches on click, ancestor reveal, or drag-hover.
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() =>
    collectAncestorIds(folders, initialFolderId),
  );
  const [knownFolderIds, setKnownFolderIds] = useState<Set<string>>(
    () => new Set(folders.map((f) => f.id)),
  );
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);

  useEffect(() => {
    if (!initialFolderId) return;
    onConsumeInitialFolder?.();
  }, [initialFolderId, onConsumeInitialFolder]);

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

  // When a newly created subfolder appears, expand only its direct parent chain so it becomes visible.
  const currentFolderIdSig = folders.map((f) => f.id).join('\0');
  const [trackedFolderSig, setTrackedFolderSig] = useState(currentFolderIdSig);
  if (trackedFolderSig !== currentFolderIdSig) {
    setTrackedFolderSig(currentFolderIdSig);
    const parentsToReveal: string[] = [];
    for (const f of folders) {
      if (!knownFolderIds.has(f.id) && f.parentId) {
        const node = tree.byId.get(f.id);
        if (node) {
          for (const ancestor of node.path.slice(0, -1)) {
            parentsToReveal.push(ancestor.id);
          }
        } else {
          parentsToReveal.push(f.parentId);
        }
      }
    }
    setKnownFolderIds(new Set(folders.map((f) => f.id)));
    if (parentsToReveal.length > 0) {
      setExpandedIds((prev) => {
        const next = new Set(prev);
        for (const id of parentsToReveal) next.add(id);
        return next;
      });
    }
  }

  const toggleExpand = useCallback((folderId: string) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(folderId)) next.delete(folderId);
      else next.add(folderId);
      return next;
    });
  }, []);

  const expandFolder = useCallback((folderId: string) => {
    setExpandedIds((prev) => {
      if (prev.has(folderId)) return prev;
      const next = new Set(prev);
      next.add(folderId);
      return next;
    });
  }, []);

  const handleSelect = useCallback(
    (next: OrganizeSelection) => {
      setContextMenu(null);
      setSelection((prev) => {
        const same =
          prev.kind === next.kind &&
          ('id' in prev ? prev.id : null) === ('id' in next ? next.id : null);
        if (!same) setQuery('');
        return next;
      });
      if (next.kind === 'folder') {
        const node = tree.byId.get(next.id);
        if (node && node.path.length > 1) {
          setExpandedIds((prev) => {
            let changed = false;
            const updated = new Set(prev);
            for (const ancestor of node.path.slice(0, -1)) {
              if (!updated.has(ancestor.id)) {
                updated.add(ancestor.id);
                changed = true;
              }
            }
            return changed ? updated : prev;
          });
        }
      }
    },
    [tree.byId],
  );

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

  const closeContextMenu = useCallback(() => setContextMenu(null), []);

  const openFolderContextMenu = useCallback(
    (e: ReactMouseEvent, node: FolderTreeNode) => {
      e.preventDefault();
      e.stopPropagation();
      const { folder } = node;
      const isCurrent =
        effectiveSelection.kind === 'folder' && effectiveSelection.id === folder.id;
      const isSingle = folder.mode === 'single' || folder.mode === 'single_random';
      const lockstepAllEnabled =
        folder.mode === 'lockstep' &&
        node.subtreeLoading.length > 0 &&
        node.subtreeEnabledLoading.length === node.subtreeLoading.length;

      const entries: ContextMenuEntry[] = [];
      if (!isCurrent) {
        entries.push({
          id: 'open',
          label: t('common.open'),
          icon: <FolderOpen size={15} />,
          onSelect: () => handleSelect({ kind: 'folder', id: folder.id }),
        });
        entries.push({ type: 'divider', id: 'div-open' });
      }

      entries.push(
        {
          id: 'new-subfolder',
          label: t('organize.newSubfolder'),
          icon: <FolderPlus size={15} />,
          disabled: busy,
          onSelect: () => onCreateFolder(folder.id),
        },
        {
          id: 'add-members',
          label: t('organize.addMembers'),
          icon: <Plus size={15} />,
          disabled: busy,
          onSelect: () => onManageFolderMembers(folder),
        },
        { type: 'divider', id: 'div-manage' },
      );

      if (node.subtreeLoading.length > 0) {
        if (folder.mode === 'single_random') {
          entries.push({
            id: 'roll-random',
            label: t('organize.rollRandom'),
            icon: <Dices size={15} />,
            disabled: busy,
            onSelect: () => onRollRandomFolder(folder.id),
          });
        }
        if (folder.mode === 'lockstep') {
          entries.push({
            id: 'toggle-lockstep',
            label: lockstepAllEnabled ? t('organize.disableAll') : t('organize.enableAll'),
            icon: lockstepAllEnabled ? <PowerOff size={15} /> : <Power size={15} />,
            disabled: busy,
            onSelect: () => onToggleFolder(folder.id, !lockstepAllEnabled),
          });
        } else {
          if (folder.mode === 'normal' && node.canEnableMore) {
            entries.push({
              id: 'enable-all',
              label: t('organize.enableAll'),
              icon: <Power size={15} />,
              disabled: busy,
              onSelect: () => onToggleFolder(folder.id, true),
            });
          }
          if (node.hasAnyEnabled) {
            entries.push({
              id: 'disable-all',
              label: isSingle ? t('organize.disableActive') : t('organize.disableAll'),
              icon: <PowerOff size={15} />,
              disabled: busy,
              onSelect: () => onToggleFolder(folder.id, false),
            });
          }
        }
      }

      entries.push(
        {
          id: 'filter-library',
          label: t('organize.filterInLibrary'),
          icon: <ExternalLink size={15} />,
          onSelect: () =>
            onOpenFilterInLibrary({
              label: node.pathLabel,
              addonIds: node.subtreeAddonIds,
            }),
        },
        { type: 'divider', id: 'div-danger' },
        {
          id: 'edit-folder',
          label: t('organize.editFolder'),
          icon: <Pencil size={15} />,
          disabled: busy,
          onSelect: () => onEditFolder(folder),
        },
        {
          id: 'delete-folder',
          label: t('organize.deleteFolder'),
          icon: <Trash2 size={15} />,
          tone: 'danger',
          disabled: busy,
          onSelect: () => onDeleteFolder(folder),
        },
      );

      setContextMenu({
        x: e.clientX,
        y: e.clientY,
        header: folder.name,
        entries,
      });
    },
    [
      busy,
      effectiveSelection,
      handleSelect,
      onCreateFolder,
      onDeleteFolder,
      onEditFolder,
      onManageFolderMembers,
      onOpenFilterInLibrary,
      onRollRandomFolder,
      onToggleFolder,
      t,
    ],
  );

  const openRootFoldersContextMenu = useCallback(
    (e: ReactMouseEvent) => {
      if (isInteractiveContextTarget(e.target)) return;
      e.preventDefault();
      e.stopPropagation();
      setContextMenu({
        x: e.clientX,
        y: e.clientY,
        entries: [
          {
            id: 'new-folder',
            label: t('organize.newFolder'),
            icon: <FolderPlus size={15} />,
            disabled: busy,
            onSelect: () => onCreateFolder(null),
          },
        ],
      });
    },
    [busy, onCreateFolder, t],
  );

  const openPresetContextMenu = useCallback(
    (e: ReactMouseEvent, profile: LoadoutProfile) => {
      e.preventDefault();
      e.stopPropagation();
      setContextMenu({
        x: e.clientX,
        y: e.clientY,
        header: profile.name,
        entries: [
          {
            id: 'apply-preset',
            label: t('common.apply'),
            icon: <Play size={15} />,
            disabled: busy,
            onSelect: () => onApplyProfile(profile.id),
          },
          {
            id: 'edit-preset',
            label: t('common.edit'),
            icon: <Pencil size={15} />,
            disabled: busy,
            onSelect: () => onEditProfile(profile),
          },
          { type: 'divider', id: 'div-preset' },
          {
            id: 'delete-preset',
            label: t('common.delete'),
            icon: <Trash2 size={15} />,
            tone: 'danger',
            disabled: busy,
            onSelect: () => onDeleteProfile(profile.id),
          },
        ],
      });
    },
    [busy, onApplyProfile, onDeleteProfile, onEditProfile, t],
  );

  const openCollectionContextMenu = useCallback(
    (e: ReactMouseEvent, col: TrackedCollectionRecord) => {
      e.preventDefault();
      e.stopPropagation();
      const visibleWids = col.memberWorkshopIds.filter((wid) => {
        const local = addonsByWorkshopId.get(wid);
        return !local || !hiddenAddonIds.has(local.id);
      });
      setContextMenu({
        x: e.clientX,
        y: e.clientY,
        header: col.title,
        entries: [
          {
            id: 'import-collection',
            label: t('organize.importToFolder'),
            icon: <FolderPlus size={15} />,
            disabled: busy,
            onSelect: () => {
              void onImportCollectionToFolder(col.collectionId).then((created) => {
                if (created) handleSelect({ kind: 'folder', id: created.id });
              });
            },
          },
          {
            id: 'filter-collection',
            label: t('organize.filterInLibrary'),
            icon: <ExternalLink size={15} />,
            onSelect: () =>
              onOpenFilterInLibrary({
                label: col.title,
                workshopIds: visibleWids,
              }),
          },
          { type: 'divider', id: 'div-collection' },
          {
            id: 'untrack-collection',
            label: t('organize.untrack'),
            icon: <Trash2 size={15} />,
            tone: 'danger',
            disabled: busy,
            onSelect: () => onUntrackCollection(col.collectionId),
          },
        ],
      });
    },
    [
      addonsByWorkshopId,
      busy,
      handleSelect,
      hiddenAddonIds,
      onImportCollectionToFolder,
      onOpenFilterInLibrary,
      onUntrackCollection,
      t,
    ],
  );

  const accessibleBundleEntries = useMemo<BundleViewEntry[]>(
    () =>
      bundles
        .map((bundle) => {
          const allMembers = bundle.memberAddonIds
            .map((id) => addonsById.get(id))
            .filter((a): a is AddonSummary => Boolean(a));
          const visibleMembers = allMembers.filter((m) => !hiddenAddonIds.has(m.id));
          return { bundle, allMembers, visibleMembers };
        })
        .filter(({ allMembers, visibleMembers }) => allMembers.length === 0 || visibleMembers.length > 0),
    [bundles, addonsById, hiddenAddonIds],
  );

  const needle = query.trim().toLowerCase();
  const visibleBundleEntries = useMemo(() => {
    if (!needle) return accessibleBundleEntries;
    return accessibleBundleEntries.filter(({ bundle, visibleMembers }) => {
      const allRedacted =
        visibleMembers.length > 0 &&
        visibleMembers.every((m) => getAddonSearchRedaction(m, filterCtx).redactTitle);
      if (!allRedacted && bundle.name.toLowerCase().includes(needle)) return true;
      return visibleMembers.some((addon) =>
        matchesAddonSearch(addon, needle, getAddonSearchRedaction(addon, filterCtx)),
      );
    });
  }, [accessibleBundleEntries, needle, filterCtx]);

  const bundleFolderLabels = useMemo(() => {
    const map = new Map<string, string>();
    for (const b of bundles) {
      const fid = tree.bundleToFolderId.get(b.id);
      const node = fid ? tree.byId.get(fid) : null;
      if (node) map.set(b.id, node.pathLabel);
    }
    return map;
  }, [bundles, tree]);

  const randomFolders = useMemo(
    () =>
      folders.filter((f) => {
        if (f.mode !== 'single_random') return false;
        const node = tree.byId.get(f.id);
        if (!node || node.subtreeLoading.length === 0) return false;
        return !node.path
          .slice(0, -1)
          .some((anc) => anc.mode === 'single' || anc.mode === 'single_random');
      }),
    [folders, tree.byId],
  );

  const inspectedBundle = inspectedBundleId
    ? (accessibleBundleEntries.find((e) => e.bundle.id === inspectedBundleId)?.bundle ?? null)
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
    const ids = randomFolders.map((f) => f.id);
    if (onRollAllRandomFolders) {
      onRollAllRandomFolders(ids);
      return;
    }
    for (const id of ids) {
      await onRollRandomFolder(id);
    }
  };

  const handleContentBackgroundContextMenu = (e: ReactMouseEvent<HTMLDivElement>) => {
    if (isInteractiveContextTarget(e.target)) return;
    if (effectiveSelection.kind === 'folder') {
      const node = tree.byId.get(effectiveSelection.id);
      if (node) {
        openFolderContextMenu(e, node);
      }
    } else if (effectiveSelection.kind === 'all' || effectiveSelection.kind === 'unorganized') {
      openRootFoldersContextMenu(e);
    }
  };

  return (
    <div className="l4a-view">
      <header className="l4a-view-header l4a-organize-header">
        <h1 className="md-headline-small">{t('nav.organize')}</h1>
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
          onSelect={handleSelect}
          tree={tree}
          dnd={dnd}
          totalAddonsCount={visibleAddonsCount}
          bundlesCount={accessibleBundleEntries.length}
          profiles={profiles}
          collections={collections}
          addonsByWorkshopId={addonsByWorkshopId}
          hiddenAddonIds={hiddenAddonIds}
          expandedIds={expandedIds}
          onToggleExpand={toggleExpand}
          busy={busy}
          onCreateFolder={onCreateFolder}
          onCreateProfile={onCreateProfile}
          onTrackCollection={onTrackCollection}
          onFolderContextMenu={openFolderContextMenu}
          onRootFoldersContextMenu={openRootFoldersContextMenu}
          onPresetContextMenu={openPresetContextMenu}
          onCollectionContextMenu={openCollectionContextMenu}
        />

        <div
          className="l4a-organize-content"
          data-organize-scroll-container="true"
          onContextMenu={handleContentBackgroundContextMenu}
        >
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
              hiddenAddonIds={hiddenAddonIds}
              namePreference={namePreference}
              collapseBundles={collapseBundles}
              onToggleCollapseBundles={onToggleCollapseBundles}
              query={query}
              onQueryChange={setQuery}
              busy={busy}
              onSelect={handleSelect}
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
              onOpenContextMenu={setContextMenu}
              onFolderContextMenu={openFolderContextMenu}
              onRootContextMenu={openRootFoldersContextMenu}
            />
          )}

          {effectiveSelection.kind === 'bundles' && (
            <BundlesTab
              bundles={bundles}
              visibleEntries={visibleBundleEntries}
              bundleFolderLabels={bundleFolderLabels}
              namePreference={namePreference}
              query={query}
              onQueryChange={setQuery}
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
                    handleSelect({ kind: 'folder', id: created.id });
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
      <ContextMenu menu={contextMenu} onClose={closeContextMenu} />

      <BundleInspectorSheet
        inspectedBundle={inspectedBundle}
        addonsById={addonsById}
        namePreference={namePreference}
        busy={busy}
        folderBadge={
          inspectedBundle
            ? getFolderBadgeFromTree(tree, tree.bundleToFolderId.get(inspectedBundle.id))
            : null
        }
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
