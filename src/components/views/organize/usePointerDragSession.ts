import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from 'react';

interface DragSession<TSource> {
  source: TSource;
  pointerId: number;
  startX: number;
  startY: number;
  x: number;
  y: number;
  active: boolean;
}

const DRAG_ACTIVATION_DISTANCE_PX = 6;
const AUTO_SCROLL_EDGE_PX = 48;
const AUTO_SCROLL_MAX_PX_PER_FRAME = 12;

export interface UsePointerDragSessionOptions<TSource, TTarget> {
  noDragSelector: string;
  canStart?: () => boolean;
  resolveTarget: (
    clientX: number,
    clientY: number,
    fallbackTarget: EventTarget | null,
    source: TSource,
  ) => TTarget | null;
  areTargetsEqual: (a: TTarget | null, b: TTarget | null) => boolean;
  onDrop: (source: TSource, target: TTarget | null) => void;
}

export function usePointerDragSession<TSource, TTarget>({
  noDragSelector,
  canStart,
  resolveTarget,
  areTargetsEqual,
  onDrop,
}: UsePointerDragSessionOptions<TSource, TTarget>) {
  const [activeDrag, setActiveDrag] = useState<{
    source: TSource;
    initialX: number;
    initialY: number;
  } | null>(null);
  const [hoveredTarget, setHoveredTarget] = useState<TTarget | null>(null);

  const ghostRef = useRef<HTMLDivElement | null>(null);
  const sessionRef = useRef<DragSession<TSource> | null>(null);
  const hoveredTargetRef = useRef<TTarget | null>(null);
  const swallowClickCleanupRef = useRef<(() => void) | null>(null);
  const autoScrollRafRef = useRef<number | null>(null);
  const wheelRafRef = useRef<number | null>(null);

  const callbacksRef = useRef({
    noDragSelector,
    canStart,
    resolveTarget,
    areTargetsEqual,
    onDrop,
  });
  useEffect(() => {
    callbacksRef.current = {
      noDragSelector,
      canStart,
      resolveTarget,
      areTargetsEqual,
      onDrop,
    };
  });

  const updateHoveredTarget = useCallback((next: TTarget | null) => {
    if (callbacksRef.current.areTargetsEqual(hoveredTargetRef.current, next)) {
      return;
    }
    hoveredTargetRef.current = next;
    setHoveredTarget(next);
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
      hoveredTargetRef.current = null;
      stopRafs();
      clearSwallowClick();
      if (typeof document !== 'undefined') {
        delete document.body.dataset.l4aDragging;
      }
      setActiveDrag(null);
      setHoveredTarget(null);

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
        updateHoveredTarget(callbacksRef.current.resolveTarget(x, y, null, source));
      }
      autoScrollRafRef.current = window.requestAnimationFrame(runAutoScrollFrame);
    };

    const handlePointerMove = (e: PointerEvent) => {
      const session = sessionRef.current;
      if (!session || e.pointerId !== session.pointerId) return;
      if (e.pointerType === 'mouse' && e.buttons === 0) {
        clearDragSession(false);
        return;
      }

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
      updateHoveredTarget(
        callbacksRef.current.resolveTarget(e.clientX, e.clientY, e.target, session.source),
      );
    };

    const handleWheelWhileDragging = () => {
      const session = sessionRef.current;
      if (!session?.active || wheelRafRef.current !== null) return;
      wheelRafRef.current = window.requestAnimationFrame(() => {
        wheelRafRef.current = null;
        const curr = sessionRef.current;
        if (!curr?.active) return;
        updateHoveredTarget(
          callbacksRef.current.resolveTarget(curr.x, curr.y, null, curr.source),
        );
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
      const target =
        callbacksRef.current.resolveTarget(e.clientX, e.clientY, e.target, source) ??
        hoveredTargetRef.current;
      clearDragSession(true);
      callbacksRef.current.onDrop(source, target);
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
      hoveredTargetRef.current = null;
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
  }, [clearDragSession, clearSwallowClick, stopRafs, updateHoveredTarget]);

  const startPointerDrag = useCallback(
    (e: ReactPointerEvent<HTMLElement>, source: TSource) => {
      if (e.button !== 0) return;
      if (callbacksRef.current.canStart && !callbacksRef.current.canStart()) return;
      const targetEl = e.target instanceof Element ? e.target : null;
      if (targetEl?.closest(callbacksRef.current.noDragSelector)) return;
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

  return {
    activeDrag,
    hoveredTarget,
    ghostRef,
    startPointerDrag,
  };
}
