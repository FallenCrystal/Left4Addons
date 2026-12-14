import { useCallback, useState, type MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  ArrowUpToLine,
  Dices,
  ExternalLink,
  Eye,
  Folder,
  FolderInput,
  FolderOpen,
  FolderPlus,
  Inbox,
  Layers,
  Lock,
  Pencil,
  Play,
  Plus,
  Power,
  PowerOff,
  Trash2,
  Unlock,
} from 'lucide-react';
import type {
  AddonFolder,
  AddonSummary,
  LoadoutProfile,
  TrackedCollectionRecord,
} from '../../../api/ipc';
import type { ContextMenuEntry, ContextMenuState } from '../../m3/primitives';
import type { ExternalAddonFilter } from '../LibraryView';
import { summarizeBundle } from '../library/helpers';
import type { BundleViewEntry } from './BundlesTab';
import { getVisibleCollectionWorkshopIds, resolveContextMenuPoint } from './helpers';
import type { FolderTreeIndex, FolderTreeNode, OrganizeSelection } from './treeHelpers';

export function isInteractiveContextTarget(target: EventTarget | null): boolean {
  return (
    target instanceof Element &&
    Boolean(
      target.closest(
        'input, textarea, select, [contenteditable="true"], .selectable, button, a[href], [role="listbox"], [role="combobox"], [role="menu"]',
      ),
    )
  );
}

export function buildInspectMenuEntry(
  label: string,
  onSelect: () => void,
  id = 'inspect',
): ContextMenuEntry {
  return {
    id,
    label,
    icon: <Eye size={15} />,
    onSelect,
  };
}

export function buildOpenExplorerMenuEntry(
  label: string,
  filePath: string,
  onOpenInFileManager: (path: string) => void,
  id = 'open-explorer',
): ContextMenuEntry {
  return {
    id,
    label,
    icon: <FolderOpen size={15} />,
    onSelect: () => onOpenInFileManager(filePath),
  };
}

export function buildFilterLibraryMenuEntry(
  label: string,
  onSelect: () => void,
  id = 'filter-library',
): ContextMenuEntry {
  return {
    id,
    label,
    icon: <ExternalLink size={15} />,
    onSelect,
  };
}

export function buildToggleItemMenuEntry(
  nextEnabled: boolean,
  label: string,
  disabled: boolean,
  onSelect: () => void,
  id = 'toggle',
): ContextMenuEntry {
  return {
    id,
    label,
    icon: nextEnabled ? <Power size={15} /> : <PowerOff size={15} />,
    disabled,
    onSelect,
  };
}

export function buildCreateBundleMenuEntry(
  label: string,
  disabled: boolean,
  onSelect: () => void,
  id = 'create-bundle',
): ContextMenuEntry {
  return {
    id,
    label,
    icon: <Layers size={15} />,
    disabled,
    onSelect,
  };
}

export function buildOpenFolderMenuEntry(
  label: string,
  onSelect: () => void,
  id = 'open-folder',
): ContextMenuEntry {
  return {
    id,
    label,
    icon: <Folder size={15} />,
    onSelect,
  };
}

export function buildPriorityMoveMenuEntries({
  busy,
  isFirst,
  isLast,
  canMoveUp,
  canMoveDown,
  labels,
  onMoveTop,
  onMoveUp,
  onMoveDown,
  onMoveBottom,
}: {
  busy: boolean;
  isFirst: boolean;
  isLast: boolean;
  canMoveUp: boolean;
  canMoveDown: boolean;
  labels: { top: string; up: string; down: string; bottom: string };
  onMoveTop: () => void;
  onMoveUp: () => void;
  onMoveDown: () => void;
  onMoveBottom: () => void;
}): ContextMenuEntry[] {
  return [
    {
      id: 'move-top',
      label: labels.top,
      icon: <ArrowUpToLine size={15} />,
      disabled: busy || isFirst,
      onSelect: onMoveTop,
    },
    {
      id: 'move-up',
      label: labels.up,
      icon: <ArrowUp size={15} />,
      disabled: busy || !canMoveUp,
      onSelect: onMoveUp,
    },
    {
      id: 'move-down',
      label: labels.down,
      icon: <ArrowDown size={15} />,
      disabled: busy || !canMoveDown,
      onSelect: onMoveDown,
    },
    {
      id: 'move-bottom',
      label: labels.bottom,
      icon: <ArrowDownToLine size={15} />,
      disabled: busy || isLast,
      onSelect: onMoveBottom,
    },
  ];
}

export function buildPriorityActionMenuEntries({
  idPrefix = 'priority',
  busy,
  boostLabel,
  demoteLabel,
  onBoost,
  onDemote,
}: {
  idPrefix?: string;
  busy: boolean;
  boostLabel: string;
  demoteLabel: string;
  onBoost?: () => void;
  onDemote?: () => void;
}): ContextMenuEntry[] {
  const entries: ContextMenuEntry[] = [];
  if (onBoost) {
    entries.push({
      id: `${idPrefix}-boost`,
      label: boostLabel,
      icon: <ArrowUpToLine size={15} />,
      disabled: busy,
      onSelect: onBoost,
    });
  }
  if (onDemote) {
    entries.push({
      id: `${idPrefix}-demote`,
      label: demoteLabel,
      icon: <ArrowDownToLine size={15} />,
      disabled: busy,
      onSelect: onDemote,
    });
  }
  return entries;
}

export function buildFolderMoveMenuEntries({
  moveId = 'move-to-folder',
  removeId = 'remove-from-folder',
  busy,
  moveLabel,
  removeLabel,
  canRemove,
  removeIcon = 'inbox',
  onMove,
  onRemove,
}: {
  moveId?: string;
  removeId?: string;
  busy: boolean;
  moveLabel: string;
  removeLabel: string;
  canRemove: boolean;
  removeIcon?: 'inbox' | 'folder';
  onMove: () => void;
  onRemove: () => void;
}): ContextMenuEntry[] {
  const entries: ContextMenuEntry[] = [
    {
      id: moveId,
      label: moveLabel,
      icon: <FolderInput size={15} />,
      disabled: busy,
      onSelect: onMove,
    },
  ];
  if (canRemove) {
    entries.push({
      id: removeId,
      label: removeLabel,
      icon: removeIcon === 'folder' ? <FolderOpen size={15} /> : <Inbox size={15} />,
      disabled: busy,
      onSelect: onRemove,
    });
  }
  return entries;
}

export interface UseOrganizeContextMenusParams {
  busy: boolean;
  effectiveSelection: OrganizeSelection;
  tree: FolderTreeIndex;
  addonsByWorkshopId: ReadonlyMap<string, AddonSummary>;
  hiddenAddonIds: ReadonlySet<string>;
  canSaveLoadOrder: boolean;
  handleSelect: (next: OrganizeSelection) => void;
  handleImportCollection: (collectionId: string) => void;
  handleBoostPriority: (targetIds: string[]) => void;
  handleDemotePriority: (targetIds: string[]) => void;
  setInspectedBundleId: (id: string | null) => void;
  onCreateFolder: (parentId: string | null) => void;
  onEditFolder: (folder: AddonFolder) => void;
  onDeleteFolder: (folder: AddonFolder) => void;
  onManageFolderMembers: (folder: AddonFolder) => void;
  onToggleFolder: (folderId: string, enabled: boolean) => void;
  onRollRandomFolder: (folderId: string) => void;
  onApplyProfile: (profileId: string) => void;
  onEditProfile: (profile: LoadoutProfile) => void;
  onDeleteProfile: (profileId: string) => void;
  onUntrackCollection: (collectionId: string) => void;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onToggleBundleLock: (bundleId: string, locked: boolean) => void;
  onDeleteBundle: (bundleId: string) => void;
  onOpenMoveToFolderDialog: (addonIds: string[]) => void;
  onMoveAddonsToFolder: (addonIds: string[], targetFolderId: string | null) => void;
  onOpenFilterInLibrary: (filter: ExternalAddonFilter) => void;
  onOpenInFileManager: (path: string) => void;
}

export function useOrganizeContextMenus({
  busy,
  effectiveSelection,
  tree,
  addonsByWorkshopId,
  hiddenAddonIds,
  canSaveLoadOrder,
  handleSelect,
  handleImportCollection,
  handleBoostPriority,
  handleDemotePriority,
  setInspectedBundleId,
  onCreateFolder,
  onEditFolder,
  onDeleteFolder,
  onManageFolderMembers,
  onToggleFolder,
  onRollRandomFolder,
  onApplyProfile,
  onEditProfile,
  onDeleteProfile,
  onUntrackCollection,
  onBulkToggle,
  onToggleBundleLock,
  onDeleteBundle,
  onOpenMoveToFolderDialog,
  onMoveAddonsToFolder,
  onOpenFilterInLibrary,
  onOpenInFileManager,
}: UseOrganizeContextMenusParams) {
  const { t } = useTranslation();
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);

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

      if (canSaveLoadOrder && node.subtreeInstalledCount > 0) {
        entries.push({
          id: 'boost-folder-priority',
          label: t('priority.boostFolderToTop'),
          icon: <ArrowUpToLine size={15} />,
          disabled: busy,
          onSelect: () => handleBoostPriority(node.subtreeAddonIds),
        });
      }

      entries.push(
        buildFilterLibraryMenuEntry(t('organize.filterInLibrary'), () =>
          onOpenFilterInLibrary({ label: node.pathLabel, addonIds: node.subtreeAddonIds }),
        ),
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
      canSaveLoadOrder,
      effectiveSelection,
      handleBoostPriority,
      handleSelect,
      onCreateFolder,
      onDeleteFolder,
      onEditFolder,
      onManageFolderMembers,
      onOpenFilterInLibrary,
      onRollRandomFolder,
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
          buildFilterLibraryMenuEntry(
            t('organize.filterInLibrary'),
            () => onOpenFilterInLibrary({ label: col.title, workshopIds: visibleWids }),
            'filter-collection',
          ),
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
        buildInspectMenuEntry(
          t('common.inspect'),
          () => setInspectedBundleId(bundle.id),
          'inspect-bundle',
        ),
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
        ...buildFolderMoveMenuEntries({
          moveId: 'move-bundle',
          removeId: 'remove-bundle-folder',
          busy,
          moveLabel: t('organize.moveToFolder'),
          removeLabel: t('organize.removeFromFolder'),
          canRemove: Boolean(folderId),
          removeIcon: 'folder',
          onMove: () => onOpenMoveToFolderDialog(bundle.memberAddonIds),
          onRemove: () => onMoveAddonsToFolder(bundle.memberAddonIds, null),
        }),
      );
      if (installedIds.length > 0 && canSaveLoadOrder) {
        entries.push(
          ...buildPriorityActionMenuEntries({
            idPrefix: 'bundle',
            busy,
            boostLabel: t('priority.boostToTop'),
            demoteLabel: t('priority.demoteToBottom'),
            onBoost: () => handleBoostPriority(installedIds),
            onDemote: () => handleDemotePriority(installedIds),
          }),
        );
      }
      entries.push(
        buildFilterLibraryMenuEntry(
          t('organize.filterInLibrary'),
          () =>
            onOpenFilterInLibrary({
              label: displayName,
              addonIds: visibleMembers.map((m) => m.id),
            }),
          'filter-bundle',
        ),
      );
      if (summary.firstPath) {
        entries.push(
          buildOpenExplorerMenuEntry(
            t('common.openInExplorer'),
            summary.firstPath,
            onOpenInFileManager,
            'open-bundle-explorer',
          ),
        );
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
      canSaveLoadOrder,
      handleBoostPriority,
      handleDemotePriority,
      onBulkToggle,
      onDeleteBundle,
      onMoveAddonsToFolder,
      onOpenFilterInLibrary,
      onOpenInFileManager,
      onOpenMoveToFolderDialog,
      onToggleBundleLock,
      openMenuAt,
      setInspectedBundleId,
      t,
      tree.bundleToFolderId,
    ],
  );

  return {
    contextMenu,
    setContextMenu,
    openFolderContextMenu,
    openRootFoldersContextMenu,
    openPresetContextMenu,
    openCollectionContextMenu,
    openBundleContextMenu,
  };
}
