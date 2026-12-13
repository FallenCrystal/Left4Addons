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
    }
  | {
      kind: 'folder';
      folderId: string;
      label: string;
      parentId: string | null;
    };

type OrganizeDropKind = 'folder' | 'unorganized' | 'root';

interface ActiveDropZone {
  zoneKey: string;
  kind: OrganizeDropKind;
  folderId: string | null;
  label: string;
  valid: boolean;
  autoExpandFolderId: string | null;
}

interface DragSession {
  source: OrganizeDragSource;
  pointerId: number;
  startX: number;
  startY: number;
  x: number;
  y: number;
  active: boolean;
}

const DRAG_ACTIVATION_DISTANCE_PX = 6;
const AUTO_EXPAND_DELAY_MS = 520;
const AUTO_SCROLL_EDGE_PX = 48;
const AUTO_SCROLL_MAX_PX_PER_FRAME = 12;

const INTERACTIVE_NO_DRAG_SELECTOR = [
  'input, textarea, select, a[href]',
  'button:not(.l4a-card-trigger):not(.l4a-tree-select):not(.l4a-folder-tile-trigger)',
  '[role="switch"], [role="checkbox"], [role="radio"], [role="combobox"], [role="option"], [role="menu"], [role="menuitem"]',
  '.md-switch, .md-checkbox, .md-radio, .md-context-menu, .l4a-blur-card-overlay, [data-no-drag="true"]',
].join(', ');

export function evaluateOrganizeDrop(
  source: OrganizeDragSource,
  kind: OrganizeDropKind,
  targetFolderId: string | null,
  folders: readonly AddonFolder[],
): { applicable: boolean; valid: boolean } {
  if (source.kind === 'addons') {
    if (source.addonIds.length === 0 || kind === 'root') {
      return { applicable: false, valid: false };
    }
    if (kind === 'unorganized') {
      const hasAnyOrganized = folders.some((f) =>
        source.addonIds.some((id) => f.addonIds.includes(id)),
      );
      return { applicable: hasAnyOrganized, valid: hasAnyOrganized };
    }
    if (!targetFolderId) {
      return { applicable: false, valid: false };
    }
    const target = folders.find((f) => f.id === targetFolderId);
    const alreadyAllInTarget =
      Boolean(target) && source.addonIds.every((id) => target!.addonIds.includes(id));
    return alreadyAllInTarget
      ? { applicable: false, valid: false }
      : { applicable: true, valid: true };
  }

  if (kind === 'unorganized') {
    return { applicable: false, valid: false };
  }
  if (kind === 'root') {
    const canPromoteToRoot = source.parentId !== null;
    return { applicable: canPromoteToRoot, valid: canPromoteToRoot };
  }
  if (!targetFolderId || targetFolderId === source.folderId || targetFolderId === source.parentId) {
    return { applicable: false, valid: false };
  }
  if (collectDescendantFolderIds(source.folderId, folders).has(targetFolderId)) {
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
}: {
  folders: readonly AddonFolder[];
  expandedIds: ReadonlySet<string>;
  busy: boolean;
  onExpandFolder: (folderId: string) => void;
  onDropAddonsToFolder: (addonIds: string[], targetFolderId: string | null) => void;
  onDropFolderToParent: (folderId: string, newParentId: string | null) => void;
}) {
  const [activeDrag, setActiveDrag] = useState<{
    source: OrganizeDragSource;
    initialX: number;
    initialY: number;
  } | null>(null);
  const [hoveredZone, setHoveredZone] = useState<ActiveDropZone | null>(null);

  const ghostRef = useRef<HTMLDivElement | null>(null);
  const sessionRef = useRef<DragSession | null>(null);
  const hoveredZoneRef = useRef<ActiveDropZone | null>(null);
  const swallowClickCleanupRef = useRef<(() => void) | null>(null);
  const autoScrollRafRef = useRef<number | null>(null);
  const wheelRafRef = useRef<number | null>(null);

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

  const autoExpandId = hoveredZone?.valid ? hoveredZone.autoExpandFolderId : null;
  useEffect(() => {
    if (!autoExpandId || latestRef.current.expandedIds.has(autoExpandId)) return;
    if (!latestRef.current.folders.some((f) => f.parentId === autoExpandId)) return;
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

  const stopRafs = useCallback(() => {
    if (typeof window === 'undefined') return;
    if (autoScrollRafRef.current !== null) {
      window.cancelAnimationFrame(autoScrollRafRef.current);
      autoScrollRafRef.current = null;
    }
    if (wheelRafRef.current !== null) {
      window.cancelAnimationFrame(wheelRafRef.current);
      wheelRafRef.current = null;
    }
  }, []);

  const clearSwallowClick = useCallback(() => {
    swallowClickCleanupRef.current?.();
    swallowClickCleanupRef.current = null;
  }, []);

  const clearDragSession = useCallback(
    (suppressClick: boolean) => {
      sessionRef.current = null;
      hoveredZoneRef.current = null;
      stopRafs();
      clearSwallowClick();
      if (typeof document !== 'undefined') {
        delete document.body.dataset.l4aDragging;
      }
      setActiveDrag(null);
      setHoveredZone(null);

      if (suppressClick && typeof window !== 'undefined') {
        let timer = 0;
        const cleanup = () => {
          window.clearTimeout(timer);
          window.removeEventListener('click', swallowClick, true);
          window.removeEventListener('pointerdown', cleanup, true);
          if (swallowClickCleanupRef.current === cleanup) {
            swallowClickCleanupRef.current = null;
          }
        };
        const swallowClick = (ev: MouseEvent) => {
          ev.preventDefault();
          ev.stopPropagation();
          cleanup();
        };
        swallowClickCleanupRef.current = cleanup;
        window.addEventListener('click', swallowClick, true);
        window.addEventListener('pointerdown', cleanup, true);
        timer = window.setTimeout(cleanup, 0);
      }
    },
    [clearSwallowClick, stopRafs],
  );

  useEffect(() => {
    const resolveZoneAtPoint = (
      clientX: number,
      clientY: number,
      fallbackTarget: EventTarget | null,
      source: OrganizeDragSource,
    ): ActiveDropZone | null => {
      let zoneEl: Element | null =
        typeof document !== 'undefined' && typeof document.elementFromPoint === 'function'
          ? (document.elementFromPoint(clientX, clientY)?.closest?.('[data-organize-drop-zone]') ??
            null)
          : null;
      if (!zoneEl && fallbackTarget instanceof Element) {
        zoneEl = fallbackTarget.closest?.('[data-organize-drop-zone]') ?? null;
      }
      while (zoneEl) {
        const zoneKey = zoneEl.getAttribute('data-organize-drop-zone') ?? '';
        const kind = (zoneEl.getAttribute('data-organize-drop-kind') ??
          'folder') as OrganizeDropKind;
        const folderId = zoneEl.getAttribute('data-organize-drop-folder-id') || null;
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

    let lastFrameTime = 0;

    const runAutoScrollFrame = (now: number) => {
      const session = sessionRef.current;
      if (!session?.active || typeof document === 'undefined') {
        autoScrollRafRef.current = null;
        return;
      }

      const dtScale =
        lastFrameTime > 0 ? Math.min(2.5, Math.max(0.5, (now - lastFrameTime) / 16.67)) : 1;
      lastFrameTime = now;

      const { x, y, source } = session;
      let scrolledAny = false;

      document
        .querySelectorAll<HTMLElement>('[data-organize-scroll-container="true"]')
        .forEach((el) => {
          const maxScroll = el.scrollHeight - el.clientHeight;
          if (maxScroll <= 1) return;
          const rect = el.getBoundingClientRect();
          if (
            rect.width <= 0 ||
            rect.height <= 0 ||
            x < rect.left - 16 ||
            x > rect.right + 16 ||
            y < rect.top - 28 ||
            y > rect.bottom + 28
          ) {
            return;
          }

          const edge = Math.min(AUTO_SCROLL_EDGE_PX, rect.height * 0.28);
          let delta = 0;
          if (y < rect.top + edge && el.scrollTop > 0) {
            const intensity = Math.min(1, Math.max(0.18, (rect.top + edge - y) / edge));
            delta = -Math.ceil(intensity * AUTO_SCROLL_MAX_PX_PER_FRAME * dtScale);
          } else if (y > rect.bottom - edge && el.scrollTop < maxScroll) {
            const intensity = Math.min(1, Math.max(0.18, (y - (rect.bottom - edge)) / edge));
            delta = Math.ceil(intensity * AUTO_SCROLL_MAX_PX_PER_FRAME * dtScale);
          }

          if (delta !== 0) {
            const before = el.scrollTop;
            el.scrollTop = Math.max(0, Math.min(maxScroll, before + delta));
            if (el.scrollTop !== before) scrolledAny = true;
          }
        });

      if (scrolledAny) {
        updateHoveredZone(resolveZoneAtPoint(x, y, null, source));
      }
      autoScrollRafRef.current = window.requestAnimationFrame(runAutoScrollFrame);
    };

    const handlePointerMove = (e: PointerEvent) => {
      const session = sessionRef.current;
      if (!session || e.pointerId !== session.pointerId) return;

      if (!session.active) {
        if (
          Math.hypot(e.clientX - session.startX, e.clientY - session.startY) <
          DRAG_ACTIVATION_DISTANCE_PX
        ) {
          return;
        }
        session.active = true;
        session.x = e.clientX;
        session.y = e.clientY;
        if (typeof document !== 'undefined') {
          document.body.dataset.l4aDragging = 'true';
        }
        setActiveDrag({
          source: session.source,
          initialX: e.clientX,
          initialY: e.clientY,
        });
        if (autoScrollRafRef.current === null) {
          lastFrameTime = 0;
          autoScrollRafRef.current = window.requestAnimationFrame(runAutoScrollFrame);
        }
      }

      session.x = e.clientX;
      session.y = e.clientY;
      if (ghostRef.current) {
        ghostRef.current.style.transform = `translate3d(${e.clientX + 14}px, ${e.clientY + 14}px, 0)`;
      }
      updateHoveredZone(resolveZoneAtPoint(e.clientX, e.clientY, e.target, session.source));
    };

    const handleWheelWhileDragging = () => {
      const session = sessionRef.current;
      if (!session?.active || wheelRafRef.current !== null) return;
      wheelRafRef.current = window.requestAnimationFrame(() => {
        wheelRafRef.current = null;
        const curr = sessionRef.current;
        if (!curr?.active) return;
        updateHoveredZone(resolveZoneAtPoint(curr.x, curr.y, null, curr.source));
      });
    };

    const handlePointerUp = (e: PointerEvent) => {
      const session = sessionRef.current;
      if (!session || e.pointerId !== session.pointerId) return;
      if (!session.active) {
        sessionRef.current = null;
        return;
      }

      const { source } = session;
      const zone =
        resolveZoneAtPoint(e.clientX, e.clientY, e.target, source) ?? hoveredZoneRef.current;
      clearDragSession(true);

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
    };

    const handlePointerCancel = (e: PointerEvent) => {
      const session = sessionRef.current;
      if (session && e.pointerId === session.pointerId) {
        clearDragSession(false);
      }
    };

    const handleAbort = () => {
      if (sessionRef.current) clearDragSession(false);
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && sessionRef.current?.active) {
        e.preventDefault();
        e.stopPropagation();
        clearDragSession(false);
      }
    };

    window.addEventListener('pointermove', handlePointerMove, { passive: true });
    window.addEventListener('wheel', handleWheelWhileDragging, { passive: true, capture: true });
    window.addEventListener('pointerup', handlePointerUp);
    window.addEventListener('pointercancel', handlePointerCancel);
    window.addEventListener('contextmenu', handleAbort, true);
    window.addEventListener('blur', handleAbort);
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      sessionRef.current = null;
      hoveredZoneRef.current = null;
      stopRafs();
      clearSwallowClick();
      if (typeof document !== 'undefined') {
        delete document.body.dataset.l4aDragging;
      }
      window.removeEventListener('pointermove', handlePointerMove);
      window.removeEventListener('wheel', handleWheelWhileDragging, true);
      window.removeEventListener('pointerup', handlePointerUp);
      window.removeEventListener('pointercancel', handlePointerCancel);
      window.removeEventListener('contextmenu', handleAbort, true);
      window.removeEventListener('blur', handleAbort);
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  }, [clearDragSession, clearSwallowClick, stopRafs, updateHoveredZone]);

  const startPointerDrag = useCallback(
    (e: ReactPointerEvent<HTMLElement>, source: OrganizeDragSource) => {
      if (latestRef.current.busy || e.button !== 0) return;
      const targetEl = e.target instanceof Element ? e.target : null;
      if (targetEl?.closest(INTERACTIVE_NO_DRAG_SELECTOR)) return;
      sessionRef.current = {
        source,
        pointerId: e.pointerId,
        startX: e.clientX,
        startY: e.clientY,
        x: e.clientX,
        y: e.clientY,
        active: false,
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

  const isDraggingNestedFolder =
    activeDrag?.source.kind === 'folder' && activeDrag.source.parentId !== null;
  const draggingFolderId =
    activeDrag?.source.kind === 'folder' ? activeDrag.source.folderId : null;
  const draggingAddonIdSet = useMemo(
    () => new Set(activeDrag?.source.kind === 'addons' ? activeDrag.source.addonIds : []),
    [activeDrag],
  );

  const dragGhostPortal =
    activeDrag && typeof document !== 'undefined'
      ? createPortal(
          <div
            ref={ghostRef}
            className="l4a-drag-ghost"
            data-drop-valid={hoveredZone ? (hoveredZone.valid ? 'true' : 'invalid') : 'idle'}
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
            <span className="l4a-drag-ghost-title l4a-truncate">{activeDrag.source.label}</span>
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
    isDraggingNestedFolder,
    draggingFolderId,
    draggingAddonIdSet,
    startPointerDrag,
    getDropZoneAttrs,
    dragGhostPortal,
  };
}
