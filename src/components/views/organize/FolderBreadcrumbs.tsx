import type { MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronRight } from 'lucide-react';
import type { FolderTreeIndex, FolderTreeNode, OrganizeSelection } from './treeHelpers';
import type { useOrganizeDragDrop } from './useOrganizeDragDrop';

export function FolderBreadcrumbs({
  currentNode,
  tree,
  dnd,
  onSelect,
  onFolderContextMenu,
}: {
  currentNode: FolderTreeNode;
  tree: FolderTreeIndex;
  dnd: ReturnType<typeof useOrganizeDragDrop>;
  onSelect: (next: OrganizeSelection) => void;
  onFolderContextMenu: (e: ReactMouseEvent, node: FolderTreeNode) => void;
}) {
  const { t } = useTranslation();
  return (
    <nav className="l4a-breadcrumbs" aria-label={t('organize.breadcrumbs')}>
      <button
        type="button"
        className="l4a-crumb-btn"
        {...dnd.getDropZoneAttrs({
          zoneKey: 'crumb:root',
          kind: 'root',
          label: t('organize.rootLevel'),
        })}
        onClick={() => onSelect({ kind: 'all' })}
      >
        {t('organize.folders')}
      </button>
      {currentNode.path.map((crumb, idx) => {
        const isLast = idx === currentNode.path.length - 1;
        const crumbNode = tree.byId.get(crumb.id) ?? null;
        return (
          <span key={crumb.id} className="l4a-crumb-segment">
            <ChevronRight size={13} className="l4a-crumb-sep" />
            <button
              type="button"
              className="l4a-crumb-btn"
              data-current={isLast ? 'true' : 'false'}
              aria-current={isLast ? 'page' : undefined}
              {...dnd.getDropZoneAttrs({
                zoneKey: `crumb:${crumb.id}`,
                kind: 'folder',
                folderId: crumb.id,
                label: crumb.name,
              })}
              onContextMenu={(e) => {
                if (crumbNode) onFolderContextMenu(e, crumbNode);
              }}
              onClick={() => onSelect({ kind: 'folder', id: crumb.id })}
            >
              {crumb.name}
            </button>
          </span>
        );
      })}
    </nav>
  );
}
