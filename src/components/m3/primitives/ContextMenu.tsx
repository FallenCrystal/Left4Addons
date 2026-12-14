import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { computeFloatingPosition, createPointVirtualElement } from './floatingPosition';
import { usePrimitiveLabel } from './labels';
import { overlayStack, useDismissableLayer } from './modalBehavior';

export interface ContextMenuItem {
  type?: 'item';
  id: string;
  label: string;
  icon?: ReactNode;
  tone?: 'default' | 'danger';
  disabled?: boolean;
  onSelect: () => void;
}

export interface ContextMenuDivider {
  type: 'divider';
  id: string;
}

export type ContextMenuEntry = ContextMenuItem | ContextMenuDivider;

export interface ContextMenuState {
  x: number;
  y: number;
  header?: string;
  entries: ContextMenuEntry[];
}

export interface ContextMenuProps {
  menu: ContextMenuState | null;
  onClose: () => void;
}

function normalizeEntries(entries: ContextMenuEntry[]): ContextMenuEntry[] {
  const out: ContextMenuEntry[] = [];
  for (const entry of entries) {
    if (entry.type === 'divider') {
      if (out.length === 0 || out[out.length - 1].type === 'divider') continue;
      out.push(entry);
    } else {
      out.push(entry);
    }
  }
  while (out.length > 0 && out[out.length - 1].type === 'divider') {
    out.pop();
  }
  return out;
}

export function ContextMenu({ menu, onClose }: ContextMenuProps) {
  const menuLabel = usePrimitiveLabel('organize.contextMenuLabel', menu?.header || undefined);
  const menuRef = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  const closedBySelectRef = useRef(false);
  const [coords, setCoords] = useState<{ left: number; top: number }>({ left: -9999, top: -9999 });

  useLayoutEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  const entries = useMemo(() => (menu ? normalizeEntries(menu.entries) : []), [menu]);
  const isOpen = Boolean(menu && entries.length > 0);

  useLayoutEffect(() => {
    if (!menu || entries.length === 0 || !menuRef.current) return;
    let cancelled = false;
    const vh = window.innerHeight || 768;

    void computeFloatingPosition({
      reference: createPointVirtualElement(menu.x, menu.y),
      floating: menuRef.current,
      placement: 'bottom-start',
      fallbackPlacements: ['bottom-end', 'top-start', 'top-end'],
      offsetPx: 0,
      padding: 8,
      maxHeightCap: Math.max(120, vh - 16),
    }).then((pos) => {
      if (cancelled) return;
      setCoords({ left: pos.x, top: pos.y });
    });

    return () => {
      cancelled = true;
    };
  }, [menu, entries.length]);

  useEffect(() => {
    if (isOpen) {
      menuRef.current?.focus({ preventScroll: true });
    }
  }, [isOpen, menu]);

  // Registered before focus restoration so cleanup pops overlayStack first.
  useDismissableLayer({
    open: isOpen,
    label: 'context-menu',
    insideRefs: [menuRef],
    scrollContainerRef: menuRef,
    dismissOnWindowBlur: true,
    onDismiss: () => onCloseRef.current(),
    onKeyDown: (e) => {
      const root = menuRef.current;
      if (!root) return;
      const items = Array.from(
        root.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)'),
      );
      if (items.length === 0) return;
      const activeIdx = items.indexOf(document.activeElement as HTMLButtonElement);
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        const next = activeIdx < 0 ? 0 : (activeIdx + 1) % items.length;
        items[next].focus();
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        const prev = activeIdx <= 0 ? items.length - 1 : activeIdx - 1;
        items[prev].focus();
      } else if (e.key === 'Home') {
        e.preventDefault();
        items[0].focus();
      } else if (e.key === 'End') {
        e.preventDefault();
        items[items.length - 1].focus();
      }
    },
  });

  useEffect(() => {
    if (!isOpen) return;
    closedBySelectRef.current = false;
    const menuEl = menuRef.current;
    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    menuEl?.focus({ preventScroll: true });

    return () => {
      const active = document.activeElement;
      const focusLeftBehind =
        !active || active === document.body || Boolean(menuEl?.contains(active));
      if (
        !closedBySelectRef.current &&
        focusLeftBehind &&
        overlayStack.length === 0 &&
        previouslyFocused?.isConnected
      ) {
        previouslyFocused.focus({ preventScroll: true });
      }
    };
  }, [isOpen]);

  if (!menu || entries.length === 0 || typeof document === 'undefined') {
    return null;
  }

  return createPortal(
    <div
      ref={menuRef}
      tabIndex={-1}
      role="menu"
      aria-label={menuLabel}
      className="md-context-menu"
      style={{
        left: `${coords.left}px`,
        top: `${coords.top}px`,
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      {menu.header && (
        <div className="md-context-menu-header l4a-truncate">{menu.header}</div>
      )}
      {entries.map((entry) => {
        if (entry.type === 'divider') {
          return <div key={entry.id} role="separator" className="md-context-menu-divider" />;
        }
        return (
          <button
            key={entry.id}
            type="button"
            role="menuitem"
            className="md-context-menu-item"
            data-tone={entry.tone ?? 'default'}
            disabled={entry.disabled}
            onClick={(e) => {
              e.stopPropagation();
              closedBySelectRef.current = true;
              onCloseRef.current();
              entry.onSelect();
            }}
          >
            {entry.icon && (
              <span className="md-context-menu-icon" aria-hidden="true">
                {entry.icon}
              </span>
            )}
            <span className="md-context-menu-label l4a-truncate">{entry.label}</span>
          </button>
        );
      })}
    </div>,
    document.body,
  );
}
