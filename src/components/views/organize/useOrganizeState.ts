import { useCallback, useMemo, useState } from 'react';
import type {
  AddonFolder,
  AddonSummary,
  BundleRecord,
  LoadoutProfile,
  LoadPriorityState,
  TrackedCollectionRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { resolveLibraryAddonCardFilter } from '../../../utils/contentFilter';
import type { BundleViewEntry } from './BundlesTab';
import { matchesBundleSearch } from './helpers';
import {
  areOrdersEqual,
  boostAddonIdsToTop,
  buildPriorityRankMaps,
  demoteAddonIdsToBottom,
  didCommittedLoadOrderChange,
  resolveEffectiveLoadOrder,
} from './priorityHelpers';
import {
  buildFolderTree,
  collectAncestorIds,
  type OrganizeSelection,
} from './treeHelpers';

export interface UseOrganizeStateParams {
  addons: AddonSummary[];
  collapseBundles: boolean;
  bundles: BundleRecord[];
  collections: TrackedCollectionRecord[];
  folders: AddonFolder[];
  profiles: LoadoutProfile[];
  loadPriority?: LoadPriorityState;
  initialSelection?: OrganizeSelection;
  selectionNonce: number;
  onImportCollectionToFolder: (collectionId: string) => Promise<AddonFolder | null>;
  onSaveLoadOrder?: (addonIds: string[]) => Promise<boolean>;
  onSelectionChange?: () => void;
}

export function useOrganizeState({
  addons,
  collapseBundles,
  bundles,
  collections,
  folders,
  profiles,
  loadPriority,
  initialSelection,
  selectionNonce,
  onImportCollectionToFolder,
  onSaveLoadOrder,
  onSelectionChange,
}: UseOrganizeStateParams) {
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

  const handleSelect = useCallback(
    (next: OrganizeSelection) => {
      onSelectionChange?.();
      setSelection((prev) => {
        const same =
          prev.kind === next.kind &&
          ('id' in prev ? prev.id : null) === ('id' in next ? next.id : null);
        if (!same) setQuery('');
        return next;
      });
    },
    [onSelectionChange],
  );

  const handleImportCollection = useCallback(
    (collectionId: string) => {
      void onImportCollectionToFolder(collectionId).then((created) => {
        if (created) handleSelect({ kind: 'folder', id: created.id });
      });
    },
    [handleSelect, onImportCollectionToFolder],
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

  return {
    effectiveSelection,
    query,
    setQuery,
    inspectedBundle,
    setInspectedBundleId,
    expandedIds,
    toggleExpand,
    expandFolder,
    priorityDraftOverride,
    setPriorityDraftOverride,
    addonsById,
    addonsByWorkshopId,
    loadingAddons,
    hiddenAddonIds,
    tree,
    priorityRankMaps,
    visibleEnabledAddonsCount,
    handleBoostPriority,
    handleDemotePriority,
    handleSelect,
    handleImportCollection,
    accessibleBundleEntries,
    visibleBundleEntries,
    randomFolders,
    selectedProfile,
    selectedCollection,
  };
}
