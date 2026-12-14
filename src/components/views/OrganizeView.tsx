import {
  useCallback,
  useMemo,
  useState,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowDownToLine,
  ArrowUpToLine,
  BookmarkPlus,
  Dices,
  ExternalLink,
  Eye,
  FolderInput,
  FolderOpen,
  FolderPlus,
  Lock,
  Pencil,
  Play,
  Plus,
  Power,
  PowerOff,
  RefreshCw,
  Trash2,
  Unlock,
} from 'lucide-react';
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
import { useContentFilterContext } from '../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../state/useAppController';
import { resolveLibraryAddonCardFilter } from '../../utils/contentFilter';
import {
  Button,
  ContextMenu,
  type ContextMenuEntry,
  type ContextMenuState,
} from '../m3/primitives';
import type { ExternalAddonFilter } from './LibraryView';
import { summarizeBundle } from './library/helpers';
import { BundleInspectorSheet } from './organize/BundleInspectorSheet';
import { BundlesTab, type BundleViewEntry } from './organize/BundlesTab';
import { CollectionDetailPane } from './organize/CollectionDetailPane';
import { FolderExplorerPane } from './organize/FolderExplorerPane';
import {
  getVisibleCollectionWorkshopIds,
  matchesBundleSearch,
  resolveContextMenuPoint,
} from './organize/helpers';
import { LoadPriorityPane } from './organize/LoadPriorityPane';
import { OrganizeTreeSidebar } from './organize/OrganizeTreeSidebar';
import { PresetDetailPane } from './organize/PresetDetailPane';
import {
  areOrdersEqual,
  boostAddonIdsToTop,
  buildPriorityRankMaps,
  demoteAddonIdsToBottom,
  didCommittedLoadOrderChange,
  resolveEffectiveLoadOrder,
} from './organize/priorityHelpers';
import {
  buildFolderTree,
  collectAncestorIds,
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

export function OrganizeView({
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
  onRollRandomFolder,
  onRollAllRandomFolders,
  onCreateProfile,
  onEditProfile,
  onDeleteProfile,
  onApplyProfile,
  onSaveLoadOrder,
  onResetLoadOrder,
  onBulkToggle,
  onToggleSingle,
  onSelectAddon,
  onSelectContentTag,
  onOpenInFileManager,
  onOpenFilterInLibrary,
  onCopy,
}: OrganizeViewProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const [selection, setSelection] = useState<OrganizeSelection>(
    () => initialSelection ?? { kind: 'all' },
  );
  const [query, setQuery] = useState('');
  const [inspectedBundleId, setInspectedBundleId] = useState<string | null>(null);
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() =>
    collectAncestorIds(folders, initialSelection?.kind === 'folder' ? initialSelection.id : null),
  );
  const [trackedSelectionNonce, setTrackedSelectionNonce] = useState(selectionNonce);
  if (trackedSelectionNonce !== selectionNonce) {
    setTrackedSelectionNonce(selectionNonce);
    if (initialSelection) {
      setSelection(initialSelection);
      if (initialSelection.kind === 'folder') {
        const ancestors = collectAncestorIds(folders, initialSelection.id);
        if (ancestors.size > 0) {
          setExpandedIds((prev) => new Set([...prev, ...ancestors]));
        }
      }
    }
    setQuery('');
  }
  const [knownFolderParents, setKnownFolderParents] = useState<Map<string, string | null>>(
    () => new Map(folders.map((f) => [f.id, f.parentId ?? null])),
  );
  const [revealedSelectionId, setRevealedSelectionId] = useState<string | null>(null);
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const [priorityDraftOverride, setPriorityDraftOverride] = useState<string[] | null>(null);
  const [trackedLoadPriority, setTrackedLoadPriority] = useState<{
    customOrderActive: boolean;
    orderedAddonIds: readonly string[];
  }>(() => ({
    customOrderActive: Boolean(loadPriority?.customOrderActive),
    orderedAddonIds: loadPriority?.orderedAddonIds ?? [],
  }));
  const currentCustomOrderActive = Boolean(loadPriority?.customOrderActive);
  const currentOrderedAddonIds = loadPriority?.orderedAddonIds ?? [];
  if (
    trackedLoadPriority.customOrderActive !== currentCustomOrderActive ||
    !areOrdersEqual(trackedLoadPriority.orderedAddonIds, currentOrderedAddonIds)
  ) {
    if (
      priorityDraftOverride !== null &&
      didCommittedLoadOrderChange(trackedLoadPriority, {
        customOrderActive: currentCustomOrderActive,
        orderedAddonIds: currentOrderedAddonIds,
      })
    ) {
      setPriorityDraftOverride(null);
    }
    setTrackedLoadPriority({
      customOrderActive: currentCustomOrderActive,
      orderedAddonIds: currentOrderedAddonIds,
    });
  }

  const addonsById = useMemo(() => new Map(addons.map((a) => [a.id, a])), [addons]);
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
      if (resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard) hidden.add(a.id);
    }
    return hidden;
  }, [addons, filterCtx]);

  const tree = useMemo(
    () => buildFolderTree(folders, addons, addonsById, bundles, collapseBundles, hiddenAddonIds),
    [folders, addons, addonsById, bundles, collapseBundles, hiddenAddonIds],
  );

  const effectiveLoadOrder = useMemo(
    () => resolveEffectiveLoadOrder(addons, loadPriority),
    [addons, loadPriority],
  );

  const priorityRankMaps = useMemo(
    () => buildPriorityRankMaps(effectiveLoadOrder, addonsById, hiddenAddonIds),
    [effectiveLoadOrder, addonsById, hiddenAddonIds],
  );

  const visibleEnabledAddonsCount = useMemo(
    () =>
      addons.filter(
        (a) => a.installState === 'installed' && a.enabled && !hiddenAddonIds.has(a.id),
      ).length,
    [addons, hiddenAddonIds],
  );

  const handleBoostPriority = useCallback(
    (targetIds: string[]) => {
      if (!onSaveLoadOrder || targetIds.length === 0) return;
      const next = boostAddonIdsToTop(effectiveLoadOrder, targetIds);
      void onSaveLoadOrder(next).then((ok) => {
        if (ok) setPriorityDraftOverride(null);
      });
    },
    [effectiveLoadOrder, onSaveLoadOrder],
  );

  const handleDemotePriority = useCallback(
    (targetIds: string[]) => {
      if (!onSaveLoadOrder || targetIds.length === 0) return;
      const next = demoteAddonIdsToBottom(effectiveLoadOrder, targetIds);
      void onSaveLoadOrder(next).then((ok) => {
        if (ok) setPriorityDraftOverride(null);
      });
    },
    [effectiveLoadOrder, onSaveLoadOrder],
  );

  const effectiveSelection = useMemo<OrganizeSelection>(() => {
    if (selection.kind === 'folder' && !tree.byId.has(selection.id)) return { kind: 'all' };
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

  if (selection !== effectiveSelection) {
    setSelection(effectiveSelection);
    setQuery('');
  }

  const selectedFolderId = effectiveSelection.kind === 'folder' ? effectiveSelection.id : null;
  const foldersChanged =
    folders.length !== knownFolderParents.size ||
    folders.some((f) => knownFolderParents.get(f.id) !== (f.parentId ?? null));
  if (foldersChanged || selectedFolderId !== revealedSelectionId) {
    const currentParents = new Map(folders.map((f) => [f.id, f.parentId ?? null]));
    const revealIds = new Set<string>();
    if (foldersChanged) {
      for (const f of folders) {
        if (f.parentId && knownFolderParents.get(f.id) !== f.parentId) {
          const node = tree.byId.get(f.id);
          for (const anc of node ? node.path.slice(0, -1) : []) revealIds.add(anc.id);
          if (!node) revealIds.add(f.parentId);
        }
      }
      setKnownFolderParents(currentParents);
    }
    if (selectedFolderId !== revealedSelectionId) {
      setRevealedSelectionId(selectedFolderId);
      if (selectedFolderId) {
        const selectedNode = tree.byId.get(selectedFolderId);
        for (const anc of selectedNode ? selectedNode.path.slice(0, -1) : []) {
          revealIds.add(anc.id);
        }
      }
    }
    setExpandedIds((prev) => {
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (currentParents.has(id)) next.add(id);
        else changed = true;
      }
      for (const id of revealIds) {
        if (!next.has(id)) {
          next.add(id);
          changed = true;
        }
      }
      return changed ? next : prev;
    });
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

  const handleSelect = useCallback((next: OrganizeSelection) => {
    setContextMenu(null);
    setSelection((prev) => {
      const same =
        prev.kind === next.kind &&
        ('id' in prev ? prev.id : null) === ('id' in next ? next.id : null);
      if (!same) setQuery('');
      return next;
    });
  }, []);

  const handleImportCollection = useCallback(
    (collectionId: string) => {
      void onImportCollectionToFolder(collectionId).then((created) => {
        if (created) handleSelect({ kind: 'folder', id: created.id });
      });
    },
    [handleSelect, onImportCollectionToFolder],
  );

  const dnd = useOrganizeDragDrop({
    folders,
    expandedIds,
    busy,
    onExpandFolder: expandFolder,
    onDropAddonsToFolder: onMoveAddonsToFolder,
    onDropFolderToParent: onMoveFolder,
  });

  const openMenuAt = useCallback(
    (e: ReactMouseEvent, entries: ContextMenuEntry[], header?: string) => {
      e.preventDefault();
      e.stopPropagation();
      const pt = resolveContextMenuPoint(e);
      setContextMenu({ x: pt.x, y: pt.y, header, entries });
    },
    [],
  );

  const openFolderContextMenu = useCallback(
    (e: ReactMouseEvent, node: FolderTreeNode) => {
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
        entries.push(
          {
            id: 'open',
            label: t('common.open'),
            icon: <FolderOpen size={15} />,
            onSelect: () => handleSelect({ kind: 'folder', id: folder.id }),
          },
          { type: 'divider', id: 'div-open' },
        );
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

      if (onSaveLoadOrder && node.subtreeInstalledCount > 0) {
        entries.push({
          id: 'boost-folder-priority',
          label: t('priority.boostFolderToTop'),
          icon: <ArrowUpToLine size={15} />,
          disabled: busy,
          onSelect: () => handleBoostPriority(node.subtreeAddonIds),
        });
      }

      entries.push(
        {
          id: 'filter-library',
          label: t('organize.filterInLibrary'),
          icon: <ExternalLink size={15} />,
          onSelect: () =>
            onOpenFilterInLibrary({ label: node.pathLabel, addonIds: node.subtreeAddonIds }),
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
      openMenuAt(e, entries, folder.name);
    },
    [
      busy,
      effectiveSelection,
      handleBoostPriority,
      handleSelect,
      onCreateFolder,
      onDeleteFolder,
      onEditFolder,
      onManageFolderMembers,
      onOpenFilterInLibrary,
      onRollRandomFolder,
      onSaveLoadOrder,
      onToggleFolder,
      openMenuAt,
      t,
    ],
  );

  const openRootFoldersContextMenu = useCallback(
    (e: ReactMouseEvent) => {
      if (isInteractiveContextTarget(e.target)) return;
      openMenuAt(e, [
        {
          id: 'new-folder',
          label: t('organize.newFolder'),
          icon: <FolderPlus size={15} />,
          disabled: busy,
          onSelect: () => onCreateFolder(null),
        },
      ]);
    },
    [busy, onCreateFolder, openMenuAt, t],
  );

  const openPresetContextMenu = useCallback(
    (e: ReactMouseEvent, profile: LoadoutProfile) =>
      openMenuAt(
        e,
        [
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
        profile.name,
      ),
    [busy, onApplyProfile, onDeleteProfile, onEditProfile, openMenuAt, t],
  );

  const openCollectionContextMenu = useCallback(
    (e: ReactMouseEvent, col: TrackedCollectionRecord) => {
      const visibleWids = getVisibleCollectionWorkshopIds(col, addonsByWorkshopId, hiddenAddonIds);
      openMenuAt(
        e,
        [
          {
            id: 'import-collection',
            label: t('organize.importToFolder'),
            icon: <FolderPlus size={15} />,
            disabled: busy,
            onSelect: () => handleImportCollection(col.collectionId),
          },
          {
            id: 'filter-collection',
            label: t('organize.filterInLibrary'),
            icon: <ExternalLink size={15} />,
            onSelect: () =>
              onOpenFilterInLibrary({ label: col.title, workshopIds: visibleWids }),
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
        col.title,
      );
    },
    [
      addonsByWorkshopId,
      busy,
      handleImportCollection,
      hiddenAddonIds,
      onOpenFilterInLibrary,
      onUntrackCollection,
      openMenuAt,
      t,
    ],
  );

  const openBundleContextMenu = useCallback(
    (e: ReactMouseEvent, entry: BundleViewEntry, displayName: string) => {
      const { bundle, allMembers, visibleMembers } = entry;
      const summary = summarizeBundle(visibleMembers);
      const toggleableIds = summary.loading.map((m) => m.id);
      const installedIds = allMembers
        .filter((m) => m.installState === 'installed')
        .map((m) => m.id);
      const folderId = tree.bundleToFolderId.get(bundle.id);
      const entries: ContextMenuEntry[] = [
        {
          id: 'inspect-bundle',
          label: t('common.inspect'),
          icon: <Eye size={15} />,
          onSelect: () => setInspectedBundleId(bundle.id),
        },
      ];
      if (toggleableIds.length > 0) {
        const nextEnabled = !summary.allLoadingEnabled;
        entries.push({
          id: 'toggle-bundle',
          label: nextEnabled ? t('common.enable') : t('common.disable'),
          icon: nextEnabled ? <Power size={15} /> : <PowerOff size={15} />,
          disabled: busy,
          onSelect: () => onBulkToggle(toggleableIds, nextEnabled),
        });
      }
      entries.push(
        { type: 'divider', id: 'div-bundle-org' },
        {
          id: 'lock-bundle',
          label: bundle.locked ? t('organize.unlock') : t('organize.lock'),
          icon: bundle.locked ? <Unlock size={15} /> : <Lock size={15} />,
          disabled: busy,
          onSelect: () => onToggleBundleLock(bundle.id, !bundle.locked),
        },
        {
          id: 'move-bundle',
          label: t('organize.moveToFolder'),
          icon: <FolderInput size={15} />,
          disabled: busy,
          onSelect: () => onOpenMoveToFolderDialog(bundle.memberAddonIds),
        },
      );
      if (folderId) {
        entries.push({
          id: 'remove-bundle-folder',
          label: t('organize.removeFromFolder'),
          icon: <FolderOpen size={15} />,
          disabled: busy,
          onSelect: () => onMoveAddonsToFolder(bundle.memberAddonIds, null),
        });
      }
      if (installedIds.length > 0 && onSaveLoadOrder) {
        entries.push(
          {
            id: 'boost-bundle',
            label: t('priority.boostToTop'),
            icon: <ArrowUpToLine size={15} />,
            disabled: busy,
            onSelect: () => handleBoostPriority(installedIds),
          },
          {
            id: 'demote-bundle',
            label: t('priority.demoteToBottom'),
            icon: <ArrowDownToLine size={15} />,
            disabled: busy,
            onSelect: () => handleDemotePriority(installedIds),
          },
        );
      }
      entries.push({
        id: 'filter-bundle',
        label: t('organize.filterInLibrary'),
        icon: <ExternalLink size={15} />,
        onSelect: () =>
          onOpenFilterInLibrary({
            label: displayName,
            addonIds: visibleMembers.map((m) => m.id),
          }),
      });
      if (summary.firstPath) {
        entries.push({
          id: 'open-bundle-explorer',
          label: t('common.openInExplorer'),
          icon: <FolderOpen size={15} />,
          onSelect: () => onOpenInFileManager(summary.firstPath!),
        });
      }
      if (bundle.kind === 'manual') {
        entries.push(
          { type: 'divider', id: 'div-bundle-del' },
          {
            id: 'delete-bundle',
            label: t('common.delete'),
            icon: <Trash2 size={15} />,
            tone: 'danger',
            disabled: busy,
            onSelect: () => onDeleteBundle(bundle.id),
          },
        );
      }
      openMenuAt(e, entries, displayName);
    },
    [
      busy,
      handleBoostPriority,
      handleDemotePriority,
      onBulkToggle,
      onDeleteBundle,
      onMoveAddonsToFolder,
      onOpenFilterInLibrary,
      onOpenInFileManager,
      onOpenMoveToFolderDialog,
      onSaveLoadOrder,
      onToggleBundleLock,
      openMenuAt,
      t,
      tree.bundleToFolderId,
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
    return accessibleBundleEntries.filter(({ bundle, allMembers, visibleMembers }) =>
      matchesBundleSearch(bundle, visibleMembers, needle, filterCtx, allMembers),
    );
  }, [accessibleBundleEntries, needle, filterCtx]);

  const randomFolders = useMemo(
    () =>
      folders.filter((f) => {
        if (f.mode !== 'single_random') return false;
        const node = tree.byId.get(f.id);
        if (!node || node.subtreeLoading.length === 0) return false;
        for (let i = 1; i < node.path.length; i += 1) {
          const parent = node.path[i - 1];
          if (parent.mode === 'single' || parent.mode === 'single_random') {
            const childBranch = tree.byId.get(node.path[i].id);
            if (!childBranch?.hasAnyEnabled) return false;
          }
        }
        return true;
      }),
    [folders, tree.byId],
  );

  const inspectedBundle = inspectedBundleId
    ? (accessibleBundleEntries.find((e) => e.bundle.id === inspectedBundleId)?.bundle ?? null)
    : null;
  if (inspectedBundleId && !inspectedBundle) {
    setInspectedBundleId(null);
  }

  const selectedProfile =
    effectiveSelection.kind === 'preset'
      ? (profiles.find((p) => p.id === effectiveSelection.id) ?? null)
      : null;
  const selectedCollection =
    effectiveSelection.kind === 'collection'
      ? (collections.find((c) => c.collectionId === effectiveSelection.id) ?? null)
      : null;

  const handleContentBackgroundContextMenu = (e: ReactMouseEvent<HTMLDivElement>) => {
    if (isInteractiveContextTarget(e.target)) return;
    if (effectiveSelection.kind === 'folder') {
      const node = tree.byId.get(effectiveSelection.id);
      if (node) openFolderContextMenu(e, node);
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
              onClick={() => onRollAllRandomFolders(randomFolders.map((f) => f.id))}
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
          bundlesCount={accessibleBundleEntries.length}
          enabledAddonsCount={visibleEnabledAddonsCount}
          loadPriority={loadPriority}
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
              priorityRankById={priorityRankMaps.allRankById}
              hiddenAddonIds={hiddenAddonIds}
              namePreference={namePreference}
              collapseBundles={collapseBundles}
              onToggleCollapseBundles={onToggleCollapseBundles}
              query={query}
              onQueryChange={setQuery}
              busy={busy}
              onSelect={handleSelect}
              onToggleFolder={onToggleFolder}
              onRollFolder={onRollRandomFolder}
              onMoveAddonsToFolder={onMoveAddonsToFolder}
              onOpenMoveDialog={onOpenMoveToFolderDialog}
              onCreateBundle={(ids) => onCreateBundle(ids)}
              onBoostPriority={onSaveLoadOrder ? handleBoostPriority : undefined}
              onDemotePriority={onSaveLoadOrder ? handleDemotePriority : undefined}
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

          {effectiveSelection.kind === 'priority' && (
            <LoadPriorityPane
              addons={addons}
              addonsById={addonsById}
              bundles={bundles}
              tree={tree}
              loadPriority={loadPriority}
              gameStatus={gameStatus}
              hiddenAddonIds={hiddenAddonIds}
              namePreference={namePreference}
              collapseBundles={collapseBundles}
              onToggleCollapseBundles={onToggleCollapseBundles}
              query={query}
              onQueryChange={setQuery}
              draftOverride={priorityDraftOverride}
              onDraftChange={setPriorityDraftOverride}
              busy={busy}
              onSaveOrder={onSaveLoadOrder ?? (async () => false)}
              onResetOrder={onResetLoadOrder ?? (async () => false)}
              onSelect={handleSelect}
              onSelectAddon={onSelectAddon}
              onInspectBundle={(id) => setInspectedBundleId(id)}
              onOpenInFileManager={onOpenInFileManager}
              onOpenContextMenu={setContextMenu}
            />
          )}

          {effectiveSelection.kind === 'bundles' && (
            <BundlesTab
              bundles={bundles}
              visibleEntries={visibleBundleEntries}
              getFolderBadge={(bid) => getFolderBadgeFromTree(tree, tree.bundleToFolderId.get(bid))}
              onSelectFolder={(fid) => handleSelect({ kind: 'folder', id: fid })}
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
              onBundleContextMenu={openBundleContextMenu}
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
              onImportToFolder={handleImportCollection}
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
      <ContextMenu menu={contextMenu} onClose={() => setContextMenu(null)} />

      <BundleInspectorSheet
        inspectedBundle={inspectedBundle}
        addonsById={addonsById}
        namePreference={namePreference}
        useIdiomaticWeaponNames={useIdiomaticWeaponNames}
        busy={busy}
        folderBadge={
          inspectedBundle
            ? getFolderBadgeFromTree(tree, tree.bundleToFolderId.get(inspectedBundle.id))
            : null
        }
        onMoveToFolder={onOpenMoveToFolderDialog}
        onRemoveFromFolder={(ids) => onMoveAddonsToFolder(ids, null)}
        onSelectContentTag={onSelectContentTag}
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
