import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { ArrowRight, Ban, Folder, Inbox, Layers, Package } from 'lucide-react';
import type { AddonFolder } from '../../../api/ipc';
import { collectDescendantFolderIds } from './treeHelpers';

export type OrganizeDragSource =
  | {
      kind: 'addons';
      addonIds: string[];
      label: string;
      count: number;
      isBundle?: boolean;
      currentFolderIds: ReadonlySet<string>;
      hasAnyOrganized: boolean;
    }
  | {
      kind: 'folder';
      folderId: string;
      label: string;
      color?: string;
      parentId: string | null;
    };

export type OrganizeDropKind = 'folder' | 'unorganized' | 'root';

export interface ActiveDropZone {
  zoneKey: string;
  kind: OrganizeDropKind;
  folderId: string | null;
  label: string;
  valid: boolean;
  autoExpandFolderId: string | null;
}

export interface UseOrganizeDragDropParams {
  folders: readonly AddonFolder[];
  expandedIds: ReadonlySet<string>;
  busy: boolean;
  onExpandFolder: (folderId: string) => void;
  onDropAddonsToFolder: (addonIds: string[], targetFolderId: string | null) => void;
  onDropFolderToParent: (folderId: string, newParentId: string | null) => void;
}

const DRAG_ACTIVATION_DISTANCE_PX = 6;
const AUTO_EXPAND_DELAY_MS = 520;

const INTERACTIVE_NO_DRAG_SELECTOR = [
  'input',
  'textarea',
  'select',
  'a[href]',
  '[role="switch"]',
  '[role="checkbox"]',
  '[role="radio"]',
  '[role="combobox"]',
  '[role="option"]',
  '.md-btn',
  '.md-icon-btn',
  '.md-switch',
  '.md-checkbox',
  '.md-radio',
  '.l4a-folder-badge',
  '.l4a-tree-chevron',
  '[data-no-drag="true"]',
].join(', ');

export function evaluateOrganizeDrop(
  source: OrganizeDragSource,
  kind: OrganizeDropKind,
  targetFolderId: string | null,
  folders: readonly AddonFolder[],
): { applicable: boolean; valid: boolean } {
  if (source.kind === 'addons') {
    if (source.addonIds.length === 0) {
      return { applicable: false, valid: false };
    }
    if (kind === 'root') {
      return { applicable: false, valid: false };
    }
    if (kind === 'unorganized') {
      return { applicable: source.hasAnyOrganized, valid: source.hasAnyOrganized };
    }
    if (!targetFolderId) {
      return { applicable: false, valid: false };
    }
    // No-op if every dragged addon already lives directly inside this exact folder.
    const alreadyAllInTarget =
      source.currentFolderIds.size === 1 &&
      source.currentFolderIds.has(targetFolderId) &&
      source.addonIds.every((id) => {
        const folder = folders.find((f) => f.id === targetFolderId);
        return Boolean(folder?.addonIds.includes(id));
      });
    if (alreadyAllInTarget) {
      return { applicable: false, valid: false };
    }
    return { applicable: true, valid: true };
  }

  // Folder drag
  if (kind === 'unorganized') {
    return { applicable: false, valid: false };
  }
  if (kind === 'root') {
    const canPromoteToRoot = source.parentId !== null;
    return { applicable: canPromoteToRoot, valid: canPromoteToRoot };
  }
  if (!targetFolderId || targetFolderId === source.folderId) {
    return { applicable: false, valid: false };
  }
  if (targetFolderId === source.parentId) {
    return { applicable: false, valid: false };
  }
  const descendants = collectDescendantFolderIds(source.folderId, folders);
  if (descendants.has(targetFolderId)) {
    // Surface invalid indicator so user sees why dropping into a child folder is blocked.
    return { applicable: true, valid: false };
  }
  return { applicable: true, valid: true };
}

export function useOrganizeDragDrop({
  folders,
  expandedIds,
  busy,
  onExpandFolder,
  onDropAddonsToFolder,
  onDropFolderToParent,
}: UseOrganizeDragDropParams) {
  const [activeDrag, setActiveDrag] = useState<{
    source: OrganizeDragSource;
    initialX: number;
    initialY: number;
  } | null>(null);
  const [hoveredZone, setHoveredZone] = useState<ActiveDropZone | null>(null);

  const ghostRef = useRef<HTMLDivElement | null>(null);
  const lastCoordsRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
  const pendingRef = useRef<{
    source: OrganizeDragSource;
    pointerId: number;
    startX: number;
    startY: number;
  } | null>(null);
  const activeDragRef = useRef<OrganizeDragSource | null>(null);
  const hoveredZoneRef = useRef<ActiveDropZone | null>(null);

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

  // Auto-expand collapsed tree folder when hovering during drag.
  const autoExpandId = hoveredZone?.valid ? hoveredZone.autoExpandFolderId : null;
  useEffect(() => {
    if (!autoExpandId) return;
    if (latestRef.current.expandedIds.has(autoExpandId)) return;
    const hasChildren = latestRef.current.folders.some((f) => f.parentId === autoExpandId);
    if (!hasChildren) return;
    const timer = window.setTimeout(() => {
      if (!latestRef.current.expandedIds.has(autoExpandId)) {
        latestRef.current.onExpandFolder(autoExpandId);
      }
    }, AUTO_EXPAND_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [autoExpandId]);

  const updateHoveredZone = useCallback((next: ActiveDropZone | null) => {
    const prev = hoveredZoneRef.current;
    if (
      prev?.zoneKey === next?.zoneKey &&
      prev?.valid === next?.valid &&
      prev?.label === next?.label
    ) {
      return;
    }
    hoveredZoneRef.current = next;
    setHoveredZone(next);
  }, []);

  const clearDragSession = useCallback(
    (suppressClick: boolean) => {
      pendingRef.current = null;
      activeDragRef.current = null;
      hoveredZoneRef.current = null;
      if (typeof document !== 'undefined') {
        delete document.body.dataset.l4aDragging;
      }
      setActiveDrag(null);
      setHoveredZone(null);

      if (suppressClick && typeof window !== 'undefined') {
        let timer = 0;
        const swallowClick = (ev: MouseEvent) => {
          ev.preventDefault();
          ev.stopPropagation();
          window.clearTimeout(timer);
          window.removeEventListener('click', swallowClick, true);
        };
        window.addEventListener('click', swallowClick, true);
        timer = window.setTimeout(() => {
          window.removeEventListener('click', swallowClick, true);
        }, 120);
      }
    },
    [],
  );

  useEffect(() => {
    const resolveZoneAtPoint = (
      clientX: number,
      clientY: number,
      fallbackTarget: EventTarget | null,
      source: OrganizeDragSource,
    ): ActiveDropZone | null => {
      let zoneEl: Element | null = null;
      if (typeof document !== 'undefined' && typeof document.elementFromPoint === 'function') {
        zoneEl =
          document.elementFromPoint(clientX, clientY)?.closest?.('[data-organize-drop-zone]') ??
          null;
      }
      if (!zoneEl && fallbackTarget instanceof Element) {
        zoneEl = fallbackTarget.closest?.('[data-organize-drop-zone]') ?? null;
      }
      while (zoneEl) {
        const zoneKey = zoneEl.getAttribute('data-organize-drop-zone') ?? '';
        const kind = (zoneEl.getAttribute('data-organize-drop-kind') ??
          'folder') as OrganizeDropKind;
        const rawFolderId = zoneEl.getAttribute('data-organize-drop-folder-id') ?? '';
        const folderId = rawFolderId ? rawFolderId : null;
        const label = zoneEl.getAttribute('data-organize-drop-label') ?? '';
        const autoExpand = zoneEl.getAttribute('data-organize-auto-expand') === 'true';

        const verdict = evaluateOrganizeDrop(source, kind, folderId, latestRef.current.folders);
        if (verdict.applicable) {
          return {
            zoneKey,
            kind,
            folderId,
            label,
            valid: verdict.valid,
            autoExpandFolderId: autoExpand && folderId ? folderId : null,
          };
        }
        zoneEl = zoneEl.parentElement?.closest?.('[data-organize-drop-zone]') ?? null;
      }
      return null;
    };

    const handlePointerMove = (e: PointerEvent) => {
      const pending = pendingRef.current;
      let currentSource = activeDragRef.current;

      if (!currentSource && pending) {
        if (e.pointerId !== pending.pointerId) return;
        const dist = Math.hypot(e.clientX - pending.startX, e.clientY - pending.startY);
        if (dist < DRAG_ACTIVATION_DISTANCE_PX) return;

        currentSource = pending.source;
        pendingRef.current = null;
        activeDragRef.current = currentSource;
        lastCoordsRef.current = { x: e.clientX, y: e.clientY };
        if (typeof document !== 'undefined') {
          document.body.dataset.l4aDragging = 'true';
        }
        setActiveDrag({
          source: currentSource,
          initialX: e.clientX,
          initialY: e.clientY,
        });
      }

      if (!currentSource) return;

      lastCoordsRef.current = { x: e.clientX, y: e.clientY };
      if (ghostRef.current) {
        ghostRef.current.style.transform = `translate3d(${e.clientX + 14}px, ${e.clientY + 14}px, 0)`;
      }

      const zone = resolveZoneAtPoint(e.clientX, e.clientY, e.target, currentSource);
      updateHoveredZone(zone);
    };

    const handlePointerUp = (e: PointerEvent) => {
      const currentSource = activeDragRef.current;
      if (!currentSource) {
        pendingRef.current = null;
        return;
      }

      const zone =
        resolveZoneAtPoint(e.clientX, e.clientY, e.target, currentSource) ??
        hoveredZoneRef.current;

      clearDragSession(true);

      if (!zone || !zone.valid || latestRef.current.busy) return;

      if (currentSource.kind === 'addons') {
        const dest = zone.kind === 'unorganized' ? null : zone.folderId;
        latestRef.current.onDropAddonsToFolder(currentSource.addonIds, dest);
      } else if (currentSource.kind === 'folder') {
        const newParent = zone.kind === 'root' ? null : zone.folderId;
        latestRef.current.onDropFolderToParent(currentSource.folderId, newParent);
      }
    };

    const handleCancel = () => {
      if (activeDragRef.current || pendingRef.current) {
        clearDragSession(false);
      }
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && activeDragRef.current) {
        e.preventDefault();
        e.stopPropagation();
        clearDragSession(false);
      }
    };

    window.addEventListener('pointermove', handlePointerMove, { passive: true });
    window.addEventListener('pointerup', handlePointerUp);
    window.addEventListener('pointercancel', handleCancel);
    window.addEventListener('blur', handleCancel);
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('pointermove', handlePointerMove);
      window.removeEventListener('pointerup', handlePointerUp);
      window.removeEventListener('pointercancel', handleCancel);
      window.removeEventListener('blur', handleCancel);
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  }, [clearDragSession, updateHoveredZone]);

  const startPointerDrag = useCallback(
    (e: ReactPointerEvent<HTMLElement>, source: OrganizeDragSource) => {
      if (latestRef.current.busy) return;
      if (e.button !== 0) return;
      const targetEl = e.target instanceof Element ? e.target : null;
      if (targetEl?.closest(INTERACTIVE_NO_DRAG_SELECTOR)) {
        return;
      }
      pendingRef.current = {
        source,
        pointerId: e.pointerId,
        startX: e.clientX,
        startY: e.clientY,
      };
    },
    [],
  );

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

  const isDraggingFolder = activeDrag?.source.kind === 'folder';
  const isDraggingNestedFolder =
    activeDrag?.source.kind === 'folder' && activeDrag.source.parentId !== null;
  const isDraggingAddons = activeDrag?.source.kind === 'addons';
  const draggingFolderId =
    activeDrag?.source.kind === 'folder' ? activeDrag.source.folderId : null;
  const draggingAddonIdSet = useMemo(
    () =>
      new Set(activeDrag?.source.kind === 'addons' ? activeDrag.source.addonIds : []),
    [activeDrag],
  );

  const dragGhostPortal =
    activeDrag && typeof document !== 'undefined'
      ? createPortal(
          <div
            ref={ghostRef}
            className="l4a-drag-ghost"
            data-drop-valid={
              hoveredZone ? (hoveredZone.valid ? 'true' : 'invalid') : 'idle'
            }
            style={{
              transform: `translate3d(${activeDrag.initialX + 14}px, ${activeDrag.initialY + 14}px, 0)`,
            }}
            aria-hidden="true"
          >
            <span className="l4a-drag-ghost-icon">
              {activeDrag.source.kind === 'folder' ? (
                <Folder size={15} />
              ) : activeDrag.source.isBundle ? (
                <Layers size={15} />
              ) : (
                <Package size={15} />
              )}
            </span>
            <span className="l4a-drag-ghost-title l4a-truncate">
              {activeDrag.source.label}
            </span>
            {activeDrag.source.kind === 'addons' && activeDrag.source.count > 1 && (
              <span className="l4a-drag-ghost-count">{activeDrag.source.count}</span>
            )}
            {hoveredZone && (
              <span
                className="l4a-drag-ghost-dest"
                data-valid={hoveredZone.valid ? 'true' : 'false'}
              >
                {hoveredZone.valid ? (
                  hoveredZone.kind === 'unorganized' ? (
                    <Inbox size={12} />
                  ) : (
                    <ArrowRight size={12} />
                  )
                ) : (
                  <Ban size={12} />
                )}
                <span className="l4a-truncate">{hoveredZone.label}</span>
              </span>
            )}
          </div>,
          document.body,
        )
      : null;

  return {
    activeDrag,
    hoveredZone,
    isDragging: Boolean(activeDrag),
    isDraggingFolder,
    isDraggingNestedFolder,
    isDraggingAddons,
    draggingFolderId,
    draggingAddonIdSet,
    startPointerDrag,
    getDropZoneAttrs,
    dragGhostPortal,
  };
}
