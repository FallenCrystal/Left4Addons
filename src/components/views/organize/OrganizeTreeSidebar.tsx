import {
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowUpDown,
  Bookmark,
  ChevronDown,
  ChevronRight,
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
import { getVisibleCollectionWorkshopIds } from './helpers';
import { FolderModeIcon } from './OrganizeShared';
import type {
  FolderTreeIndex,
  FolderTreeNode,
  OrganizeSelection,
} from './treeHelpers';
import type { useOrganizeDragDrop } from './useOrganizeDragDrop';

type DragDropController = ReturnType<typeof useOrganizeDragDrop>;

function TreeNavRow({
  active,
  icon,
  label,
  count,
  statusDot,
  dropZoneAttrs,
  onContextMenu,
  onClick,
}: {
  active: boolean;
  icon: ReactNode;
  label: string;
  count: ReactNode;
  statusDot?: 'all' | 'partial' | 'off' | 'conflict';
  dropZoneAttrs?: ReturnType<DragDropController['getDropZoneAttrs']>;
  onContextMenu?: (e: ReactMouseEvent<HTMLDivElement>) => void;
  onClick: () => void;
}) {
  return (
    <div
      className="l4a-tree-row"
      data-active={active ? 'true' : 'false'}
      {...dropZoneAttrs}
      onContextMenu={onContextMenu}
    >
      <button
        type="button"
        className="l4a-tree-select"
        aria-current={active ? 'page' : undefined}
        onClick={onClick}
      >
        {icon}
        <span className="l4a-tree-label l4a-truncate">{label}</span>
        {statusDot && (
          <span className="l4a-tree-status-dot" data-state={statusDot} aria-hidden="true" />
        )}
        <span className="l4a-tree-count">{count}</span>
      </button>
    </div>
  );
}

function CollapsibleTreeSection({
  title,
  count,
  open,
  onToggle,
  addLabel,
  busy,
  onAdd,
  isEmpty,
  emptyLabel,
  children,
}: {
  title: string;
  count: number;
  open: boolean;
  onToggle: () => void;
  addLabel: string;
  busy: boolean;
  onAdd: () => void;
  isEmpty: boolean;
  emptyLabel: string;
  children: ReactNode;
}) {
  return (
    <div className="l4a-tree-section">
      <div className="l4a-tree-section-head">
        <button
          type="button"
          className="l4a-tree-section-toggle"
          aria-expanded={open}
          onClick={onToggle}
        >
          {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          <span className="md-label-medium l4a-tree-section-title">{title}</span>
          <span className="l4a-tree-count">{count}</span>
        </button>
        <IconButton size="sm" label={addLabel} disabled={busy} onClick={onAdd}>
          <Plus size={14} />
        </IconButton>
      </div>
      {open &&
        (isEmpty ? (
          <div className="l4a-tree-empty md-body-small">{emptyLabel}</div>
        ) : (
          children
        ))}
    </div>
  );
}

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

  const renderFolderNode = (node: FolderTreeNode) => {
    const { folder, children, depth } = node;
    const hasChildren = children.length > 0;
    const isExpanded = expandedIds.has(folder.id);
    const isActive = selection.kind === 'folder' && selection.id === folder.id;
    const isBeingDragged = dnd.draggingFolderId === folder.id;
    const dotState = node.hasSubtreeConflict
      ? 'conflict'
      : node.isEffectivelyActive
        ? 'all'
        : node.hasAnyEnabled
          ? 'partial'
          : 'off';

    const rowStyle = {
      paddingLeft: `calc(6px + ${depth} * var(--tree-indent, 14px))`,
      '--folder-accent': folder.color || undefined,
    } as CSSProperties;

    return (
      <div key={folder.id} className="l4a-tree-branch">
        <div
          className="l4a-tree-row"
          style={rowStyle}
          data-active={isActive ? 'true' : 'false'}
          data-dragging={isBeingDragged ? 'true' : 'false'}
          {...dnd.getDropZoneAttrs({
            zoneKey: `tree:${folder.id}`,
            kind: 'folder',
            folderId: folder.id,
            label: folder.name,
            autoExpand: hasChildren,
          })}
          onContextMenu={(e) => onFolderContextMenu(e, node)}
          onPointerDown={(e) =>
            dnd.startPointerDrag(e, {
              kind: 'folder',
              folderId: folder.id,
              label: folder.name,
              parentId: folder.parentId ?? null,
            })
          }
        >
          {hasChildren ? (
            <button
              type="button"
              className="l4a-tree-chevron"
              aria-label={isExpanded ? t('organize.collapseFolder') : t('organize.expandFolder')}
              aria-expanded={isExpanded}
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                onToggleExpand(folder.id);
              }}
            >
              {isExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            </button>
          ) : (
            <span className="l4a-tree-chevron-spacer" aria-hidden="true" />
          )}

          <button
            type="button"
            className="l4a-tree-select"
            aria-current={isActive ? 'page' : undefined}
            onClick={() => onSelect({ kind: 'folder', id: folder.id })}
            onDoubleClick={() => {
              if (hasChildren) onToggleExpand(folder.id);
            }}
          >
            <span className="l4a-tree-folder-glyph" aria-hidden="true">
              <FolderModeIcon mode={folder.mode} open={isActive || isExpanded} size={14} />
            </span>
            <span className="l4a-tree-label l4a-truncate">{folder.name}</span>
            {node.subtreeLoading.length > 0 && (
              <span className="l4a-tree-status-dot" data-state={dotState} aria-hidden="true" />
            )}
            <span className="l4a-tree-count">{node.recursiveItemCount}</span>
          </button>
        </div>

        {hasChildren && isExpanded && (
          <div className="l4a-tree-children">{children.map(renderFolderNode)}</div>
        )}
      </div>
    );
  };

  return (
    <nav
      className="l4a-tree-sidebar"
      data-organize-scroll-container="true"
      aria-label={t('organize.treeNavLabel')}
    >
      <div className="l4a-tree-section">
        <TreeNavRow
          active={selection.kind === 'all'}
          icon={<Package size={15} style={{ flexShrink: 0 }} />}
          label={t('organize.viewAll')}
          count={tree.totalItemCount}
          onClick={() => onSelect({ kind: 'all' })}
        />
        <TreeNavRow
          active={selection.kind === 'unorganized'}
          icon={<Inbox size={15} style={{ flexShrink: 0 }} />}
          label={t('organize.viewUnorganized')}
          count={tree.unorganizedItemCount}
          dropZoneAttrs={dnd.getDropZoneAttrs({
            zoneKey: 'tree:unorganized',
            kind: 'unorganized',
            label: t('organize.viewUnorganized'),
          })}
          onClick={() => onSelect({ kind: 'unorganized' })}
        />
        <TreeNavRow
          active={selection.kind === 'bundles'}
          icon={<Layers size={15} style={{ flexShrink: 0 }} />}
          label={t('organize.bundles')}
          count={bundlesCount}
          onClick={() => onSelect({ kind: 'bundles' })}
        />
        <TreeNavRow
          active={selection.kind === 'priority'}
          icon={<ArrowUpDown size={15} style={{ flexShrink: 0 }} />}
          label={t('priority.navTitle')}
          count={enabledAddonsCount}
          statusDot={
            loadPriority?.addonlistOutOfSync
              ? 'conflict'
              : loadPriority?.customOrderActive
                ? 'all'
                : undefined
          }
          onClick={() => onSelect({ kind: 'priority' })}
        />
      </div>

      <div className="l4a-divider" />

      <div className="l4a-tree-section" onContextMenu={onRootFoldersContextMenu}>
        <div
          className="l4a-tree-section-head"
          {...dnd.getDropZoneAttrs({
            zoneKey: 'tree:root-head',
            kind: 'root',
            label: t('organize.rootLevel'),
          })}
        >
          <span className="md-label-medium l4a-tree-section-title">{t('organize.folders')}</span>
          <IconButton
            size="sm"
            label={t('organize.newFolder')}
            disabled={busy}
            onClick={() => onCreateFolder(null)}
          >
            <Plus size={14} />
          </IconButton>
        </div>

        {dnd.isDraggingNestedFolder && (
          <div
            className="l4a-tree-root-drop"
            {...dnd.getDropZoneAttrs({
              zoneKey: 'tree:root-banner',
              kind: 'root',
              label: t('organize.rootLevel'),
            })}
          >
            <CornerLeftUp size={13} />
            <span className="l4a-truncate">{t('organize.dropToRoot')}</span>
          </div>
        )}

        {tree.roots.length === 0 ? (
          <div className="l4a-tree-empty md-body-small">{t('organize.noFoldersHint')}</div>
        ) : (
          <div>{tree.roots.map(renderFolderNode)}</div>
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
            icon={<SlidersHorizontal size={14} style={{ flexShrink: 0 }} />}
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
          const visibleWids = getVisibleCollectionWorkshopIds(
            col,
            addonsByWorkshopId,
            hiddenAddonIds,
          );
          const installed = visibleWids.filter(
            (wid) => addonsByWorkshopId.get(wid)?.installState === 'installed',
          ).length;
          return (
            <TreeNavRow
              key={col.collectionId}
              active={selection.kind === 'collection' && selection.id === col.collectionId}
              icon={<Bookmark size={14} style={{ flexShrink: 0 }} />}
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
