import type { CSSProperties, MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { FolderModeIcon } from './OrganizeShared';
import type { FolderTreeNode, OrganizeSelection } from './treeHelpers';
import type { useOrganizeDragDrop } from './useOrganizeDragDrop';

export function FolderTreeBranch({
  node,
  selection,
  expandedIds,
  dnd,
  onSelect,
  onToggleExpand,
  onFolderContextMenu,
}: {
  node: FolderTreeNode;
  selection: OrganizeSelection;
  expandedIds: ReadonlySet<string>;
  dnd: ReturnType<typeof useOrganizeDragDrop>;
  onSelect: (next: OrganizeSelection) => void;
  onToggleExpand: (folderId: string) => void;
  onFolderContextMenu: (e: ReactMouseEvent, node: FolderTreeNode) => void;
}) {
  const { t } = useTranslation();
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
    <div className="l4a-tree-branch">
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
        <div className="l4a-tree-children">
          {children.map((child) => (
            <FolderTreeBranch
              key={child.folder.id}
              node={child}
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
  );
}
