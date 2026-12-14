import { useCallback, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from 'react';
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

const menuEntry = (
  id: string,
  label: string,
  icon: ReactNode,
  onSelect: () => void,
  opts?: { disabled?: boolean; tone?: 'danger' },
): ContextMenuEntry => ({
  id,
  label,
  icon,
  onSelect,
  ...(opts?.disabled !== undefined ? { disabled: opts.disabled } : {}),
  ...(opts?.tone ? { tone: opts.tone } : {}),
});

const divider = (id: string): ContextMenuEntry => ({ type: 'divider', id });

export const buildInspectMenuEntry = (label: string, onSelect: () => void, id = 'inspect') =>
  menuEntry(id, label, <Eye size={15} />, onSelect);

export const buildOpenExplorerMenuEntry = (
  label: string,
  filePath: string,
  onOpenInFileManager: (path: string) => void,
  id = 'open-explorer',
) => menuEntry(id, label, <FolderOpen size={15} />, () => onOpenInFileManager(filePath));

export const buildFilterLibraryMenuEntry = (
  label: string,
  onSelect: () => void,
  id = 'filter-library',
) => menuEntry(id, label, <ExternalLink size={15} />, onSelect);

export const buildToggleItemMenuEntry = (
  nextEnabled: boolean,
  label: string,
  disabled: boolean,
  onSelect: () => void,
  id = 'toggle',
) =>
  menuEntry(
    id,
    label,
    nextEnabled ? <Power size={15} /> : <PowerOff size={15} />,
    onSelect,
    { disabled },
  );

export const buildCreateBundleMenuEntry = (
  label: string,
  disabled: boolean,
  onSelect: () => void,
  id = 'create-bundle',
) => menuEntry(id, label, <Layers size={15} />, onSelect, { disabled });

export const buildOpenFolderMenuEntry = (
  label: string,
  onSelect: () => void,
  id = 'open-folder',
) => menuEntry(id, label, <Folder size={15} />, onSelect);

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
    menuEntry('move-top', labels.top, <ArrowUpToLine size={15} />, onMoveTop, {
      disabled: busy || isFirst,
    }),
    menuEntry('move-up', labels.up, <ArrowUp size={15} />, onMoveUp, {
      disabled: busy || !canMoveUp,
    }),
    menuEntry('move-down', labels.down, <ArrowDown size={15} />, onMoveDown, {
      disabled: busy || !canMoveDown,
    }),
    menuEntry('move-bottom', labels.bottom, <ArrowDownToLine size={15} />, onMoveBottom, {
      disabled: busy || isLast,
    }),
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
  return [
    ...(onBoost
      ? [menuEntry(`${idPrefix}-boost`, boostLabel, <ArrowUpToLine size={15} />, onBoost, { disabled: busy })]
      : []),
    ...(onDemote
      ? [menuEntry(`${idPrefix}-demote`, demoteLabel, <ArrowDownToLine size={15} />, onDemote, { disabled: busy })]
      : []),
  ];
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
  return [
    menuEntry(moveId, moveLabel, <FolderInput size={15} />, onMove, { disabled: busy }),
    ...(canRemove
      ? [
          menuEntry(
            removeId,
            removeLabel,
            removeIcon === 'folder' ? <FolderOpen size={15} /> : <Inbox size={15} />,
            onRemove,
            { disabled: busy },
          ),
        ]
      : []),
  ];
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

export function useOrganizeContextMenus(p: UseOrganizeContextMenusParams) {
  const {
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
  } = p;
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

      const toggleEntries: ContextMenuEntry[] = [];
      if (node.subtreeLoading.length > 0) {
        if (folder.mode === 'single_random') {
          toggleEntries.push(
            menuEntry('roll-random', t('organize.rollRandom'), <Dices size={15} />, () =>
              onRollRandomFolder(folder.id), { disabled: busy }),
          );
        }
        if (folder.mode === 'lockstep') {
          toggleEntries.push(
            buildToggleItemMenuEntry(
              !lockstepAllEnabled,
              lockstepAllEnabled ? t('organize.disableAll') : t('organize.enableAll'),
              busy,
              () => onToggleFolder(folder.id, !lockstepAllEnabled),
              'toggle-lockstep',
            ),
          );
        } else {
          if (folder.mode === 'normal' && node.canEnableMore) {
            toggleEntries.push(
              buildToggleItemMenuEntry(true, t('organize.enableAll'), busy, () =>
                onToggleFolder(folder.id, true), 'enable-all'),
            );
          }
          if (node.hasAnyEnabled) {
            toggleEntries.push(
              buildToggleItemMenuEntry(
                false,
                isSingle ? t('organize.disableActive') : t('organize.disableAll'),
                busy,
                () => onToggleFolder(folder.id, false),
                'disable-all',
              ),
            );
          }
        }
      }

      const entries: ContextMenuEntry[] = [
        ...(!isCurrent
          ? [
              menuEntry('open', t('common.open'), <FolderOpen size={15} />, () =>
                handleSelect({ kind: 'folder', id: folder.id })),
              divider('div-open'),
            ]
          : []),
        menuEntry('new-subfolder', t('organize.newSubfolder'), <FolderPlus size={15} />, () =>
          onCreateFolder(folder.id), { disabled: busy }),
        menuEntry('add-members', t('organize.addMembers'), <Plus size={15} />, () =>
          onManageFolderMembers(folder), { disabled: busy }),
        divider('div-manage'),
        ...toggleEntries,
        ...(canSaveLoadOrder && node.subtreeInstalledCount > 0
          ? [
              menuEntry(
                'boost-folder-priority',
                t('priority.boostFolderToTop'),
                <ArrowUpToLine size={15} />,
                () => handleBoostPriority(node.subtreeAddonIds),
                { disabled: busy },
              ),
            ]
          : []),
        buildFilterLibraryMenuEntry(t('organize.filterInLibrary'), () =>
          onOpenFilterInLibrary({ label: node.pathLabel, addonIds: node.subtreeAddonIds }),
        ),
        divider('div-danger'),
        menuEntry('edit-folder', t('organize.editFolder'), <Pencil size={15} />, () =>
          onEditFolder(folder), { disabled: busy }),
        menuEntry('delete-folder', t('organize.deleteFolder'), <Trash2 size={15} />, () =>
          onDeleteFolder(folder), { disabled: busy, tone: 'danger' }),
      ];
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
        menuEntry('new-folder', t('organize.newFolder'), <FolderPlus size={15} />, () =>
          onCreateFolder(null), { disabled: busy }),
      ]);
    },
    [busy, onCreateFolder, openMenuAt, t],
  );

  const openPresetContextMenu = useCallback(
    (e: ReactMouseEvent, profile: LoadoutProfile) =>
      openMenuAt(
        e,
        [
          menuEntry('apply-preset', t('common.apply'), <Play size={15} />, () =>
            onApplyProfile(profile.id), { disabled: busy }),
          menuEntry('edit-preset', t('common.edit'), <Pencil size={15} />, () =>
            onEditProfile(profile), { disabled: busy }),
          divider('div-preset'),
          menuEntry('delete-preset', t('common.delete'), <Trash2 size={15} />, () =>
            onDeleteProfile(profile.id), { disabled: busy, tone: 'danger' }),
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
          menuEntry('import-collection', t('organize.importToFolder'), <FolderPlus size={15} />, () =>
            handleImportCollection(col.collectionId), { disabled: busy }),
          buildFilterLibraryMenuEntry(
            t('organize.filterInLibrary'),
            () => onOpenFilterInLibrary({ label: col.title, workshopIds: visibleWids }),
            'filter-collection',
          ),
          divider('div-collection'),
          menuEntry('untrack-collection', t('organize.untrack'), <Trash2 size={15} />, () =>
            onUntrackCollection(col.collectionId), { disabled: busy, tone: 'danger' }),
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
      const installedIds = allMembers.filter((m) => m.installState === 'installed').map((m) => m.id);
      const folderId = tree.bundleToFolderId.get(bundle.id);
      const nextEnabled = !summary.allLoadingEnabled;

      const entries: ContextMenuEntry[] = [
        buildInspectMenuEntry(t('common.inspect'), () => setInspectedBundleId(bundle.id), 'inspect-bundle'),
        ...(toggleableIds.length > 0
          ? [
              buildToggleItemMenuEntry(
                nextEnabled,
                nextEnabled ? t('common.enable') : t('common.disable'),
                busy,
                () => onBulkToggle(toggleableIds, nextEnabled),
                'toggle-bundle',
              ),
            ]
          : []),
        divider('div-bundle-org'),
        menuEntry(
          'lock-bundle',
          bundle.locked ? t('organize.unlock') : t('organize.lock'),
          bundle.locked ? <Unlock size={15} /> : <Lock size={15} />,
          () => onToggleBundleLock(bundle.id, !bundle.locked),
          { disabled: busy },
        ),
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
        ...(installedIds.length > 0 && canSaveLoadOrder
          ? buildPriorityActionMenuEntries({
              idPrefix: 'bundle',
              busy,
              boostLabel: t('priority.boostToTop'),
              demoteLabel: t('priority.demoteToBottom'),
              onBoost: () => handleBoostPriority(installedIds),
              onDemote: () => handleDemotePriority(installedIds),
            })
          : []),
        buildFilterLibraryMenuEntry(
          t('organize.filterInLibrary'),
          () => onOpenFilterInLibrary({ label: displayName, addonIds: visibleMembers.map((m) => m.id) }),
          'filter-bundle',
        ),
        ...(summary.firstPath
          ? [
              buildOpenExplorerMenuEntry(
                t('common.openInExplorer'),
                summary.firstPath,
                onOpenInFileManager,
                'open-bundle-explorer',
              ),
            ]
          : []),
        ...(bundle.kind === 'manual'
          ? [
              divider('div-bundle-del'),
              menuEntry('delete-bundle', t('common.delete'), <Trash2 size={15} />, () =>
                onDeleteBundle(bundle.id), { disabled: busy, tone: 'danger' }),
            ]
          : []),
      ];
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
