import {
  computePosition,
  flip,
  offset,
  shift,
  size,
  type Middleware,
  type Placement,
  type ReferenceElement,
  type VirtualElement,
} from '@floating-ui/dom';

export interface FloatingPositionOptions {
  reference: ReferenceElement;
  floating: HTMLElement;
  placement?: Placement;
  fallbackPlacements?: Placement[];
  offsetPx?: number;
  padding?: number;
  maxHeightCap?: number;
  minHeightFloor?: number;
}

export interface FloatingPositionResult {
  x: number;
  y: number;
  placement: Placement;
  maxHeight?: number;
}

export function createPointVirtualElement(x: number, y: number): VirtualElement {
  return {
    getBoundingClientRect: () => ({
      x,
      y,
      width: 0,
      height: 0,
      top: y,
      right: x,
      bottom: y,
      left: x,
    }),
  };
}

export function createRectVirtualElement(rect: DOMRect): VirtualElement {
  return {
    getBoundingClientRect: () => rect,
  };
}

export async function computeFloatingPosition({
  reference,
  floating,
  placement = 'bottom',
  fallbackPlacements,
  offsetPx = 0,
  padding = 8,
  maxHeightCap,
  minHeightFloor = 96,
}: FloatingPositionOptions): Promise<FloatingPositionResult> {
  let computedMaxHeight: number | undefined;
  const middleware: Middleware[] = [];

  if (offsetPx !== 0) {
    middleware.push(offset(offsetPx));
  }

  middleware.push(
    flip({
      padding,
      fallbackPlacements,
    }),
  );

  middleware.push(shift({ padding }));

  middleware.push(
    size({
      padding,
      apply({ availableHeight, elements }) {
        if (maxHeightCap !== undefined) {
          const clamped = Math.max(
            minHeightFloor,
            Math.min(maxHeightCap, Math.floor(availableHeight)),
          );
          computedMaxHeight = clamped;
          elements.floating.style.maxHeight = `${clamped}px`;
        }
      },
    }),
  );

  const pos = await computePosition(reference, floating, {
    strategy: 'fixed',
    placement,
    middleware,
  });

  return {
    x: pos.x,
    y: pos.y,
    placement: pos.placement,
    maxHeight: computedMaxHeight,
  };
}
