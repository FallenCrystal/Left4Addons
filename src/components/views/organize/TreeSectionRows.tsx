import type { MouseEvent as ReactMouseEvent, ReactNode } from 'react';
import { ChevronDown, ChevronRight, Plus } from 'lucide-react';
import { IconButton } from '../../m3/primitives';
import type { useOrganizeDragDrop } from './useOrganizeDragDrop';

type DragDropController = ReturnType<typeof useOrganizeDragDrop>;

export function TreeNavRow({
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

export function CollapsibleTreeSection({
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
