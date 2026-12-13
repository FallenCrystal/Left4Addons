import { useState, type DragEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Bookmark,
  ChevronDown,
  ChevronRight,
  CircleDot,
  Dices,
  Folder,
  FolderOpen,
  Inbox,
  Layers,
  Link2,
  Package,
  Pencil,
  Play,
  Plus,
  SlidersHorizontal,
} from 'lucide-react';
import type {
  AddonFolder,
  AddonSummary,
  FolderMode,
  LoadoutProfile,
  TrackedCollectionRecord,
} from '../../../api/ipc';
import { IconButton } from '../../m3/primitives';
import {
  L4A_DRAG_MIME,
  parseDragPayload,
  serializeDragPayload,
  type FolderTreeIndex,
  type FolderTreeNode,
  type OrganizeSelection,
} from './treeHelpers';

export function FolderModeIcon({
  mode,
  open = false,
  size = 15,
  color,
}: {
  mode: FolderMode;
  open?: boolean;
  size?: number;
  color?: string;
}) {
  const style = color ? { color, flexShrink: 0 } : { flexShrink: 0 };
  if (mode === 'single') return <CircleDot size={size} style={style} />;
  if (mode === 'single_random') return <Dices size={size} style={style} />;
  if (mode === 'lockstep') return <Link2 size={size} style={style} />;
  return open ? <FolderOpen size={size} style={style} /> : <Folder size={size} style={style} />;
}

export interface OrganizeTreeSidebarProps {
  selection: OrganizeSelection;
  onSelect: (next: OrganizeSelection) => void;
  tree: FolderTreeIndex;
  totalAddonsCount: number;
  bundlesCount: number;
  profiles: LoadoutProfile[];
  collections: TrackedCollectionRecord[];
  addonsByWorkshopId: ReadonlyMap<string, AddonSummary>;
  expandedIds: Set<string>;
  onToggleExpand: (folderId: string) => void;
  busy: boolean;
  onCreateFolder: (parentId: string | null) => void;
  onEditFolder: (folder: AddonFolder) => void;
  onRollFolder: (folderId: string) => void;
  onDropAddonsToFolder: (addonIds: string[], targetFolderId: string | null) => void;
  onDropFolderToParent: (folderId: string, newParentId: string | null) => void;
  onCreateProfile: () => void;
  onApplyProfile: (profileId: string) => void;
  onTrackCollection: () => void;
}

export function OrganizeTreeSidebar({
  selection,
  onSelect,
  tree,
  totalAddonsCount,
  bundlesCount,
  profiles,
  collections,
  addonsByWorkshopId,
  expandedIds,
  onToggleExpand,
  busy,
  onCreateFolder,
  onEditFolder,
  onRollFolder,
  onDropAddonsToFolder,
  onDropFolderToParent,
  onCreateProfile,
  onApplyProfile,
  onTrackCollection,
}: OrganizeTreeSidebarProps) {
  const { t } = useTranslation();
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const [presetsOpen, setPresetsOpen] = useState(true);
  const [collectionsOpen, setCollectionsOpen] = useState(true);

  const readPayload = (e: DragEvent) => {
    const raw =
      e.dataTransfer.getData(L4A_DRAG_MIME) || e.dataTransfer.getData('text/plain');
    return parseDragPayload(raw);
  };

  const allowDrop = (e: DragEvent, targetKey: string) => {
    e.preventDefault();
    e.dataTransfer.dropEffect = 'move';
    if (dropTarget !== targetKey) setDropTarget(targetKey);
  };

  const handleDropToFolder = (e: DragEvent, targetFolderId: string | null) => {
    e.preventDefault();
    setDropTarget(null);
    const payload = readPayload(e);
    if (!payload) return;
    if (payload.kind === 'addons' && payload.addonIds && payload.addonIds.length > 0) {
      onDropAddonsToFolder(payload.addonIds, targetFolderId);
    } else if (payload.kind === 'folder' && payload.folderId) {
      if (payload.folderId !== targetFolderId) {
        onDropFolderToParent(payload.folderId, targetFolderId);
      }
    }
  };

  const renderFolderNode = (node: FolderTreeNode) => {
    const { folder, children, depth } = node;
    const hasChildren = children.length > 0;
    const isExpanded = expandedIds.has(folder.id);
    const isActive = selection.kind === 'folder' && selection.id === folder.id;
    const isDrop = dropTarget === `folder:${folder.id}`;
    const hasConflict =
      (folder.mode === 'single' || folder.mode === 'single_random') &&
      node.activeLogicalUnits > 1;
    const hasEnabled = node.subtreeEnabledLoading.length > 0;
    const allEnabled =
      node.subtreeLoading.length > 0 &&
      node.subtreeEnabledLoading.length === node.subtreeLoading.length;

    return (
      <div key={folder.id} className="l4a-tree-branch">
        <div
          className="l4a-tree-row"
          style={{ paddingLeft: 10 + depth * 16 }}
          data-active={isActive ? 'true' : 'false'}
          data-drop-target={isDrop ? 'true' : 'false'}
          draggable={!busy}
          onDragStart={(e) => {
            e.stopPropagation();
            const serialized = serializeDragPayload({ kind: 'folder', folderId: folder.id });
            e.dataTransfer.setData(L4A_DRAG_MIME, serialized);
            e.dataTransfer.setData('text/plain', serialized);
            e.dataTransfer.effectAllowed = 'move';
          }}
          onDragOver={(e) => allowDrop(e, `folder:${folder.id}`)}
          onDragLeave={() => {
            if (dropTarget === `folder:${folder.id}`) setDropTarget(null);
          }}
          onDrop={(e) => handleDropToFolder(e, folder.id)}
        >
          {hasChildren ? (
            <button
              type="button"
              className="l4a-tree-chevron"
              aria-label={isExpanded ? t('organize.collapseFolder') : t('organize.expandFolder')}
              aria-expanded={isExpanded}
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
            <FolderModeIcon
              mode={folder.mode}
              open={isActive || isExpanded}
              size={15}
              color={folder.color || undefined}
            />
            <span className="l4a-tree-label l4a-truncate">{folder.name}</span>
            {node.subtreeLoading.length > 0 && (
              <span
                className="l4a-tree-status-dot"
                data-state={
                  hasConflict
                    ? 'conflict'
                    : allEnabled
                      ? 'all'
                      : hasEnabled
                        ? 'partial'
                        : 'off'
                }
                aria-hidden="true"
              />
            )}
            <span className="l4a-tree-count">{node.recursiveItemCount}</span>
          </button>

          <div className="l4a-tree-hover-actions">
            {folder.mode === 'single_random' && (
              <IconButton
                size="sm"
                label={t('organize.rollRandom')}
                disabled={busy}
                onClick={(e) => {
                  e.stopPropagation();
                  onRollFolder(folder.id);
                }}
              >
                <Dices size={13} />
              </IconButton>
            )}
            <IconButton
              size="sm"
              label={t('organize.newSubfolder')}
              disabled={busy}
              onClick={(e) => {
                e.stopPropagation();
                onCreateFolder(folder.id);
              }}
            >
              <Plus size={13} />
            </IconButton>
            <IconButton
              size="sm"
              label={t('common.edit')}
              disabled={busy}
              onClick={(e) => {
                e.stopPropagation();
                onEditFolder(folder);
              }}
            >
              <Pencil size={12} />
            </IconButton>
          </div>
        </div>

        {hasChildren && isExpanded && (
          <div className="l4a-tree-children" role="group">
            {children.map(renderFolderNode)}
          </div>
        )}
      </div>
    );
  };

  return (
    <nav className="l4a-tree-sidebar" aria-label={t('organize.treeNavLabel')}>
      {/* Smart Views */}
      <div className="l4a-tree-section">
        <div
          className="l4a-tree-row"
          data-active={selection.kind === 'all' ? 'true' : 'false'}
        >
          <button
            type="button"
            className="l4a-tree-select"
            aria-current={selection.kind === 'all' ? 'page' : undefined}
            onClick={() => onSelect({ kind: 'all' })}
          >
            <Package size={15} style={{ flexShrink: 0 }} />
            <span className="l4a-tree-label l4a-truncate">{t('organize.viewAll')}</span>
            <span className="l4a-tree-count">{totalAddonsCount}</span>
          </button>
        </div>

        <div
          className="l4a-tree-row"
          data-active={selection.kind === 'unorganized' ? 'true' : 'false'}
          data-drop-target={dropTarget === 'unorganized' ? 'true' : 'false'}
          onDragOver={(e) => allowDrop(e, 'unorganized')}
          onDragLeave={() => {
            if (dropTarget === 'unorganized') setDropTarget(null);
          }}
          onDrop={(e) => handleDropToFolder(e, null)}
        >
          <button
            type="button"
            className="l4a-tree-select"
            aria-current={selection.kind === 'unorganized' ? 'page' : undefined}
            onClick={() => onSelect({ kind: 'unorganized' })}
          >
            <Inbox size={15} style={{ flexShrink: 0 }} />
            <span className="l4a-tree-label l4a-truncate">{t('organize.viewUnorganized')}</span>
            <span className="l4a-tree-count">{tree.unorganizedAddonIds.length}</span>
          </button>
        </div>

        <div
          className="l4a-tree-row"
          data-active={selection.kind === 'bundles' ? 'true' : 'false'}
        >
          <button
            type="button"
            className="l4a-tree-select"
            aria-current={selection.kind === 'bundles' ? 'page' : undefined}
            onClick={() => onSelect({ kind: 'bundles' })}
          >
            <Layers size={15} style={{ flexShrink: 0 }} />
            <span className="l4a-tree-label l4a-truncate">{t('organize.bundles')}</span>
            <span className="l4a-tree-count">{bundlesCount}</span>
          </button>
        </div>
      </div>

      <div className="l4a-divider" />

      {/* Folder Tree */}
      <div
        className="l4a-tree-section"
        data-drop-target={dropTarget === 'root' ? 'true' : 'false'}
        onDragOver={(e) => {
          // Allow dropping a nested folder onto the Folders header to move it back to root
          if (e.target === e.currentTarget) {
            allowDrop(e, 'root');
          }
        }}
        onDragLeave={() => {
          if (dropTarget === 'root') setDropTarget(null);
        }}
        onDrop={(e) => {
          if (e.target === e.currentTarget) {
            handleDropToFolder(e, null);
          }
        }}
      >
        <div
          className="l4a-tree-section-head"
          data-drop-target={dropTarget === 'root-head' ? 'true' : 'false'}
          onDragOver={(e) => allowDrop(e, 'root-head')}
          onDragLeave={() => {
            if (dropTarget === 'root-head') setDropTarget(null);
          }}
          onDrop={(e) => handleDropToFolder(e, null)}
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

        {tree.roots.length === 0 ? (
          <div className="l4a-tree-empty md-body-small">{t('organize.noFoldersHint')}</div>
        ) : (
          <div role="tree" aria-label={t('organize.folders')}>
            {tree.roots.map(renderFolderNode)}
          </div>
        )}
      </div>

      <div className="l4a-divider" />

      {/* Presets */}
      <div className="l4a-tree-section">
        <div className="l4a-tree-section-head">
          <button
            type="button"
            className="l4a-tree-section-toggle"
            aria-expanded={presetsOpen}
            onClick={() => setPresetsOpen((v) => !v)}
          >
            {presetsOpen ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
            <span className="md-label-medium l4a-tree-section-title">
              {t('organize.profiles')}
            </span>
            <span className="l4a-tree-count">{profiles.length}</span>
          </button>
          <IconButton
            size="sm"
            label={t('organize.newProfile')}
            disabled={busy}
            onClick={onCreateProfile}
          >
            <Plus size={14} />
          </IconButton>
        </div>

        {presetsOpen &&
          (profiles.length === 0 ? (
            <div className="l4a-tree-empty md-body-small">{t('common.empty')}</div>
          ) : (
            profiles.map((profile) => {
              const isActive = selection.kind === 'preset' && selection.id === profile.id;
              return (
                <div
                  key={profile.id}
                  className="l4a-tree-row"
                  data-active={isActive ? 'true' : 'false'}
                >
                  <button
                    type="button"
                    className="l4a-tree-select"
                    aria-current={isActive ? 'page' : undefined}
                    onClick={() => onSelect({ kind: 'preset', id: profile.id })}
                  >
                    <SlidersHorizontal size={14} style={{ flexShrink: 0 }} />
                    <span className="l4a-tree-label l4a-truncate">{profile.name}</span>
                    <span className="l4a-tree-count">{profile.enabledAddonIds.length}</span>
                  </button>
                  <div className="l4a-tree-hover-actions">
                    <IconButton
                      size="sm"
                      label={t('common.apply')}
                      disabled={busy}
                      onClick={(e) => {
                        e.stopPropagation();
                        onApplyProfile(profile.id);
                      }}
                    >
                      <Play size={12} />
                    </IconButton>
                  </div>
                </div>
              );
            })
          ))}
      </div>

      <div className="l4a-divider" />

      {/* Tracked Steam Collections */}
      <div className="l4a-tree-section">
        <div className="l4a-tree-section-head">
          <button
            type="button"
            className="l4a-tree-section-toggle"
            aria-expanded={collectionsOpen}
            onClick={() => setCollectionsOpen((v) => !v)}
          >
            {collectionsOpen ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
            <span className="md-label-medium l4a-tree-section-title">
              {t('organize.collections')}
            </span>
            <span className="l4a-tree-count">{collections.length}</span>
          </button>
          <IconButton
            size="sm"
            label={t('organize.newCollection')}
            disabled={busy}
            onClick={onTrackCollection}
          >
            <Plus size={14} />
          </IconButton>
        </div>

        {collectionsOpen &&
          (collections.length === 0 ? (
            <div className="l4a-tree-empty md-body-small">{t('common.empty')}</div>
          ) : (
            collections.map((col) => {
              const isActive =
                selection.kind === 'collection' && selection.id === col.collectionId;
              const installed = col.memberWorkshopIds.filter(
                (wid) => addonsByWorkshopId.get(wid)?.installState === 'installed',
              ).length;
              return (
                <div
                  key={col.collectionId}
                  className="l4a-tree-row"
                  data-active={isActive ? 'true' : 'false'}
                >
                  <button
                    type="button"
                    className="l4a-tree-select"
                    aria-current={isActive ? 'page' : undefined}
                    onClick={() => onSelect({ kind: 'collection', id: col.collectionId })}
                  >
                    <Bookmark size={14} style={{ flexShrink: 0 }} />
                    <span className="l4a-tree-label l4a-truncate">{col.title}</span>
                    {col.removedUpstreamIds.length > 0 && (
                      <span
                        className="l4a-tree-status-dot"
                        data-state="conflict"
                        aria-hidden="true"
                      />
                    )}
                    <span className="l4a-tree-count">
                      {installed}/{col.memberWorkshopIds.length}
                    </span>
                  </button>
                </div>
              );
            })
          ))}
      </div>
    </nav>
  );
}
