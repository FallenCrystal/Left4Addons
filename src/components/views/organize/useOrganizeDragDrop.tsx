import { useCallback, useEffect, useMemo, useRef } from 'react';
import { ArrowRight, Ban, Folder, Inbox, Layers, Package } from 'lucide-react';
import type { AddonFolder } from '../../../api/ipc';
import { DragGhostPortal } from './DragGhostPortal';
import {
  evaluateOrganizeDrop as evaluateOrganizeDropRule,
  resolveOrganizeDropTarget,
  type OrganizeDragSource,
  type OrganizeDropKind,
  type OrganizeHoverResult,
} from './dragRules';
import { usePointerDragSession } from './usePointerDragSession';

export type { OrganizeDragSource };

export function evaluateOrganizeDrop(
  ...args: Parameters<typeof evaluateOrganizeDropRule>
): ReturnType<typeof evaluateOrganizeDropRule> {
  return evaluateOrganizeDropRule(...args);
}

const AUTO_EXPAND_DELAY_MS = 520;

const INTERACTIVE_NO_DRAG_SELECTOR = [
  'input, textarea, select, a[href]',
  'button:not(.l4a-card-trigger):not(.l4a-tree-select):not(.l4a-folder-tile-trigger)',
  '[role="switch"], [role="checkbox"], [role="radio"], [role="combobox"], [role="option"], [role="menu"], [role="menuitem"]',
  '.md-switch, .md-checkbox, .md-radio, .md-context-menu, .l4a-blur-card-overlay, [data-no-drag="true"]',
].join(', ');

export function useOrganizeDragDrop({
  folders,
  expandedIds,
  busy,
  onExpandFolder,
  onDropAddonsToFolder,
  onDropFolderToParent,
}: {
  folders: readonly AddonFolder[];
  expandedIds: ReadonlySet<string>;
  busy: boolean;
  onExpandFolder: (folderId: string) => void;
  onDropAddonsToFolder: (addonIds: string[], targetFolderId: string | null) => void;
  onDropFolderToParent: (folderId: string, newParentId: string | null) => void;
}) {
  const latestRef = useRef({
    folders,
    expandedIds,
    busy,
    onExpandFolder,
    onDropAddonsToFolder,
    onDropFolderToParent,
  });
  useEffect(() => {
    latestRef.current = {
      folders,
      expandedIds,
      busy,
      onExpandFolder,
      onDropAddonsToFolder,
      onDropFolderToParent,
    };
  });

  const {
    activeDrag,
    hoveredTarget,
    ghostRef,
    startPointerDrag,
  } = usePointerDragSession<OrganizeDragSource, OrganizeHoverResult>({
    noDragSelector: INTERACTIVE_NO_DRAG_SELECTOR,
    canStart: () => !latestRef.current.busy,
    resolveTarget: (clientX, clientY, fallbackTarget, source) =>
      resolveOrganizeDropTarget(clientX, clientY, fallbackTarget, source, latestRef.current.folders),
    areTargetsEqual: (a, b) => {
      const az = a?.zone ?? null;
      const bz = b?.zone ?? null;
      return (
        az?.zoneKey === bz?.zoneKey &&
        az?.valid === bz?.valid &&
        az?.label === bz?.label &&
        (a?.autoExpandId ?? null) === (b?.autoExpandId ?? null)
      );
    },
    autoExpand: {
      delayMs: AUTO_EXPAND_DELAY_MS,
      getExpandId: (target) => target?.autoExpandId ?? null,
      canExpand: (id) =>
        !latestRef.current.expandedIds.has(id) &&
        latestRef.current.folders.some((f) => f.parentId === id),
      onExpand: (id) => latestRef.current.onExpandFolder(id),
    },
    onDrop: (source, target) => {
      const zone = target?.zone ?? null;
      if (!zone || !zone.valid || latestRef.current.busy) return;
      if (source.kind === 'addons') {
        latestRef.current.onDropAddonsToFolder(
          source.addonIds,
          zone.kind === 'unorganized' ? null : zone.folderId,
        );
      } else {
        latestRef.current.onDropFolderToParent(
          source.folderId,
          zone.kind === 'root' ? null : zone.folderId,
        );
      }
    },
  });

  const hoveredZone = hoveredTarget?.zone ?? null;

  const getDropZoneAttrs = useCallback(
    (params: {
      zoneKey: string;
      kind: OrganizeDropKind;
      folderId?: string | null;
      label: string;
      autoExpand?: boolean;
    }) => {
      const isHovered = hoveredZone?.zoneKey === params.zoneKey;
      const dropState: 'valid' | 'invalid' | 'none' = isHovered
        ? hoveredZone.valid
          ? 'valid'
          : 'invalid'
        : 'none';
      return {
        'data-organize-drop-zone': params.zoneKey,
        'data-organize-drop-kind': params.kind,
        'data-organize-drop-folder-id': params.folderId ?? '',
        'data-organize-drop-label': params.label,
        'data-organize-auto-expand': params.autoExpand ? 'true' : undefined,
        'data-drop-state': dropState,
      };
    },
    [hoveredZone],
  );

  const isDraggingNestedFolder =
    activeDrag?.source.kind === 'folder' && activeDrag.source.parentId !== null;
  const draggingFolderId =
    activeDrag?.source.kind === 'folder' ? activeDrag.source.folderId : null;
  const draggingAddonIdSet = useMemo(
    () => new Set(activeDrag?.source.kind === 'addons' ? activeDrag.source.addonIds : []),
    [activeDrag],
  );

  const dragGhostPortal = activeDrag ? (
    <DragGhostPortal
      initialX={activeDrag.initialX}
      initialY={activeDrag.initialY}
      ghostRef={ghostRef}
      ariaHidden
      icon={
        activeDrag.source.kind === 'folder' ? (
          <Folder size={15} />
        ) : activeDrag.source.isBundle ? (
          <Layers size={15} />
        ) : (
          <Package size={15} />
        )
      }
      title={activeDrag.source.label}
      count={activeDrag.source.kind === 'addons' ? activeDrag.source.count : undefined}
      destination={
        hoveredZone
          ? {
              label: hoveredZone.label,
              valid: hoveredZone.valid,
              icon: hoveredZone.valid ? (
                hoveredZone.kind === 'unorganized' ? (
                  <Inbox size={12} />
                ) : (
                  <ArrowRight size={12} />
                )
              ) : (
                <Ban size={12} />
              ),
            }
          : null
      }
    />
  ) : null;

  return {
    isDraggingNestedFolder,
    draggingFolderId,
    draggingAddonIdSet,
    startPointerDrag,
    getDropZoneAttrs,
    dragGhostPortal,
  };
}
