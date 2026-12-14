import type { ReactNode, RefObject } from 'react';
import { createPortal } from 'react-dom';

export interface DragGhostPortalProps {
  initialX: number;
  initialY: number;
  ghostRef: RefObject<HTMLDivElement | null>;
  icon: ReactNode;
  rank?: number;
  title: string;
  count?: number;
  destination?: {
    label: string;
    valid: boolean;
    icon: ReactNode;
  } | null;
  ariaHidden?: boolean;
}

export function DragGhostPortal({
  initialX,
  initialY,
  ghostRef,
  icon,
  rank,
  title,
  count,
  destination,
  ariaHidden,
}: DragGhostPortalProps) {
  if (typeof document === 'undefined') return null;
  return createPortal(
    <div
      ref={ghostRef}
      className="l4a-drag-ghost"
      style={{
        transform: `translate3d(${initialX + 14}px, ${initialY + 14}px, 0)`,
      }}
      aria-hidden={ariaHidden}
    >
      <span className="l4a-drag-ghost-icon">{icon}</span>
      {rank !== undefined && (
        <span className="md-mono" style={{ opacity: 0.78, flexShrink: 0 }}>
          #{rank}
        </span>
      )}
      <span className="l4a-drag-ghost-title l4a-truncate">{title}</span>
      {count !== undefined && count > 1 && <span className="l4a-drag-ghost-count">{count}</span>}
      {destination && (
        <span
          className="l4a-drag-ghost-dest"
          data-valid={destination.valid ? 'true' : 'false'}
        >
          {destination.icon}
          <span className="l4a-truncate">{destination.label}</span>
        </span>
      )}
    </div>,
    document.body,
  );
}
