import { useState, type MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowUpDown,
  Bookmark,
  CornerLeftUp,
  Inbox,
  Layers,
  Package,
  Plus,
  SlidersHorizontal,
} from 'lucide-react';
import type {
  AddonSummary,
  LoadoutProfile,
  LoadPriorityState,
  TrackedCollectionRecord,
} from '../../../api/ipc';
import { IconButton } from '../../m3/primitives';
import { FolderTreeBranch } from './FolderTreeBranch';
import { getVisibleCollectionWorkshopIds } from './helpers';
import type { FolderTreeIndex, FolderTreeNode, OrganizeSelection } from './treeHelpers';
import { CollapsibleTreeSection, TreeNavRow } from './TreeSectionRows';
import type { useOrganizeDragDrop } from './useOrganizeDragDrop';

export interface OrganizeTreeSidebarProps {
  selection: OrganizeSelection;
  onSelect: (next: OrganizeSelection) => void;
  tree: FolderTreeIndex;
  dnd: ReturnType<typeof useOrganizeDragDrop>;
  bundlesCount: number;
  enabledAddonsCount: number;
  loadPriority?: LoadPriorityState;
  profiles: LoadoutProfile[];
  collections: TrackedCollectionRecord[];
  addonsByWorkshopId: ReadonlyMap<string, AddonSummary>;
  hiddenAddonIds: ReadonlySet<string>;
  expandedIds: ReadonlySet<string>;
  onToggleExpand: (folderId: string) => void;
  busy: boolean;
  onCreateFolder: (parentId: string | null) => void;
  onCreateProfile: () => void;
  onTrackCollection: () => void;
  onFolderContextMenu: (e: ReactMouseEvent, node: FolderTreeNode) => void;
  onRootFoldersContextMenu: (e: ReactMouseEvent) => void;
  onPresetContextMenu: (e: ReactMouseEvent, profile: LoadoutProfile) => void;
  onCollectionContextMenu: (e: ReactMouseEvent, collection: TrackedCollectionRecord) => void;
}

export function OrganizeTreeSidebar({
  selection,
  onSelect,
  tree,
  dnd,
  bundlesCount,
  enabledAddonsCount,
  loadPriority,
  profiles,
  collections,
  addonsByWorkshopId,
  hiddenAddonIds,
  expandedIds,
  onToggleExpand,
  busy,
  onCreateFolder,
  onCreateProfile,
  onTrackCollection,
  onFolderContextMenu,
  onRootFoldersContextMenu,
  onPresetContextMenu,
  onCollectionContextMenu,
}: OrganizeTreeSidebarProps) {
  const { t } = useTranslation();
  const [presetsOpen, setPresetsOpen] = useState(true);
  const [collectionsOpen, setCollectionsOpen] = useState(true);

  const iconStyle = { flexShrink: 0 };
  const topNavItems = [
    { kind: 'all' as const, icon: <Package size={15} style={iconStyle} />, label: t('organize.viewAll'), count: tree.totalItemCount },
    {
      kind: 'unorganized' as const,
      icon: <Inbox size={15} style={iconStyle} />,
      label: t('organize.viewUnorganized'),
      count: tree.unorganizedItemCount,
      dropZoneAttrs: dnd.getDropZoneAttrs({
        zoneKey: 'tree:unorganized',
        kind: 'unorganized',
        label: t('organize.viewUnorganized'),
      }),
    },
    { kind: 'bundles' as const, icon: <Layers size={15} style={iconStyle} />, label: t('organize.bundles'), count: bundlesCount },
    {
      kind: 'priority' as const,
      icon: <ArrowUpDown size={15} style={iconStyle} />,
      label: t('priority.navTitle'),
      count: enabledAddonsCount,
      statusDot: loadPriority?.addonlistOutOfSync
        ? ('conflict' as const)
        : loadPriority?.customOrderActive
          ? ('all' as const)
          : undefined,
    },
  ];

  return (
    <nav className="l4a-tree-sidebar" data-organize-scroll-container="true" aria-label={t('organize.treeNavLabel')}>
      <div className="l4a-tree-section">
        {topNavItems.map((item) => (
          <TreeNavRow
            key={item.kind}
            active={selection.kind === item.kind}
            icon={item.icon}
            label={item.label}
            count={item.count}
            statusDot={item.statusDot}
            dropZoneAttrs={item.dropZoneAttrs}
            onClick={() => onSelect({ kind: item.kind })}
          />
        ))}
      </div>

      <div className="l4a-divider" />

      <div className="l4a-tree-section" onContextMenu={onRootFoldersContextMenu}>
        <div
          className="l4a-tree-section-head"
          {...dnd.getDropZoneAttrs({ zoneKey: 'tree:root-head', kind: 'root', label: t('organize.rootLevel') })}
        >
          <span className="md-label-medium l4a-tree-section-title">{t('organize.folders')}</span>
          <IconButton size="sm" label={t('organize.newFolder')} disabled={busy} onClick={() => onCreateFolder(null)}>
            <Plus size={14} />
          </IconButton>
        </div>

        {dnd.isDraggingNestedFolder && (
          <div
            className="l4a-tree-root-drop"
            {...dnd.getDropZoneAttrs({ zoneKey: 'tree:root-banner', kind: 'root', label: t('organize.rootLevel') })}
          >
            <CornerLeftUp size={13} />
            <span className="l4a-truncate">{t('organize.dropToRoot')}</span>
          </div>
        )}

        {tree.roots.length === 0 ? (
          <div className="l4a-tree-empty md-body-small">{t('organize.noFoldersHint')}</div>
        ) : (
          <div>
            {tree.roots.map((node) => (
              <FolderTreeBranch
                key={node.folder.id}
                node={node}
                selection={selection}
                expandedIds={expandedIds}
                dnd={dnd}
                onSelect={onSelect}
                onToggleExpand={onToggleExpand}
                onFolderContextMenu={onFolderContextMenu}
              />
            ))}
          </div>
        )}
      </div>

      <div className="l4a-divider" />

      <CollapsibleTreeSection
        title={t('organize.profiles')}
        count={profiles.length}
        open={presetsOpen}
        onToggle={() => setPresetsOpen((v) => !v)}
        addLabel={t('organize.newProfile')}
        busy={busy}
        onAdd={onCreateProfile}
        isEmpty={profiles.length === 0}
        emptyLabel={t('common.empty')}
      >
        {profiles.map((profile) => (
          <TreeNavRow
            key={profile.id}
            active={selection.kind === 'preset' && selection.id === profile.id}
            icon={<SlidersHorizontal size={14} style={iconStyle} />}
            label={profile.name}
            count={profile.enabledAddonIds.length}
            onContextMenu={(e) => onPresetContextMenu(e, profile)}
            onClick={() => onSelect({ kind: 'preset', id: profile.id })}
          />
        ))}
      </CollapsibleTreeSection>

      <div className="l4a-divider" />

      <CollapsibleTreeSection
        title={t('organize.collections')}
        count={collections.length}
        open={collectionsOpen}
        onToggle={() => setCollectionsOpen((v) => !v)}
        addLabel={t('organize.newCollection')}
        busy={busy}
        onAdd={onTrackCollection}
        isEmpty={collections.length === 0}
        emptyLabel={t('common.empty')}
      >
        {collections.map((col) => {
          const visibleWids = getVisibleCollectionWorkshopIds(col, addonsByWorkshopId, hiddenAddonIds);
          const installed = visibleWids.filter(
            (wid) => addonsByWorkshopId.get(wid)?.installState === 'installed',
          ).length;
          return (
            <TreeNavRow
              key={col.collectionId}
              active={selection.kind === 'collection' && selection.id === col.collectionId}
              icon={<Bookmark size={14} style={iconStyle} />}
              label={col.title}
              statusDot={col.removedUpstreamIds.length > 0 ? 'conflict' : undefined}
              count={`${installed}/${visibleWids.length}`}
              onContextMenu={(e) => onCollectionContextMenu(e, col)}
              onClick={() => onSelect({ kind: 'collection', id: col.collectionId })}
            />
          );
        })}
      </CollapsibleTreeSection>
    </nav>
  );
}
