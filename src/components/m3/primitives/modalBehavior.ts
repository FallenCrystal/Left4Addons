import type { RefObject } from 'react';
import { useEffect, useRef } from 'react';

export const FOCUSABLE_SELECTOR =
  'button:not([disabled]):not([tabindex="-1"]), [href]:not([tabindex="-1"]), input:not([disabled]):not([tabindex="-1"]), select:not([disabled]):not([tabindex="-1"]), textarea:not([disabled]):not([tabindex="-1"]), [tabindex]:not([tabindex="-1"])';

export const overlayStack: symbol[] = [];
const modalStack: symbol[] = [];

export function useModalBehavior(
  open: boolean,
  containerRef: RefObject<HTMLElement | null>,
  onClose: () => void,
) {
  const onCloseRef = useRef(onClose);
  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    if (!open) return;
    const token = Symbol('overlay');
    overlayStack.push(token);
    modalStack.push(token);

    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    const frame = window.requestAnimationFrame(() => {
      const container = containerRef.current;
      if (!container) return;
      if (!container.contains(document.activeElement)) {
        const autoFocusEl = container.querySelector<HTMLElement>('[autofocus]');
        const firstFocusable = autoFocusEl ?? container.querySelector<HTMLElement>(FOCUSABLE_SELECTOR);
        (firstFocusable ?? container).focus();
      }
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (overlayStack[overlayStack.length - 1] !== token) return;
        e.preventDefault();
        e.stopPropagation();
        onCloseRef.current();
        return;
      }

      if (e.key === 'Tab') {
        if (modalStack[modalStack.length - 1] !== token) return;
        const container = containerRef.current;
        if (!container) return;
        const focusables = Array.from(
          container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR),
        ).filter((el) => el.offsetParent !== null);
        if (focusables.length === 0) {
          e.preventDefault();
          container.focus();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (e.shiftKey) {
          if (document.activeElement === first || !container.contains(document.activeElement)) {
            e.preventDefault();
            last.focus();
          }
        } else if (
          document.activeElement === last ||
          !container.contains(document.activeElement)
        ) {
          e.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      window.cancelAnimationFrame(frame);
      window.removeEventListener('keydown', onKeyDown, true);
      const overlayIdx = overlayStack.lastIndexOf(token);
      if (overlayIdx >= 0) overlayStack.splice(overlayIdx, 1);
      const modalIdx = modalStack.lastIndexOf(token);
      if (modalIdx >= 0) modalStack.splice(modalIdx, 1);
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
    };
  }, [open, containerRef]);
}

export type DismissReason = 'pointerdown' | 'escape' | 'tab' | 'scroll' | 'resize' | 'blur';

export interface UseDismissableLayerOptions {
  open: boolean;
  label?: string;
  insideRefs: ReadonlyArray<RefObject<HTMLElement | null>>;
  scrollContainerRef?: RefObject<HTMLElement | null>;
  onDismiss: (reason: DismissReason) => void;
  onKeyDown?: (e: KeyboardEvent) => void;
  dismissOnWindowBlur?: boolean;
}

export function useDismissableLayer({
  open,
  label = 'layer',
  insideRefs,
  scrollContainerRef,
  onDismiss,
  onKeyDown,
  dismissOnWindowBlur = false,
}: UseDismissableLayerOptions) {
  const insideRefsRef = useRef(insideRefs);
  const onDismissRef = useRef(onDismiss);
  const onKeyDownRef = useRef(onKeyDown);

  useEffect(() => {
    insideRefsRef.current = insideRefs;
    onDismissRef.current = onDismiss;
    onKeyDownRef.current = onKeyDown;
  });

  useEffect(() => {
    if (!open) return;
    const token = Symbol(label);
    overlayStack.push(token);

    const handlePointerDown = (e: PointerEvent) => {
      const target = e.target;
      if (
        target instanceof Node &&
        insideRefsRef.current.some((ref) => ref.current?.contains(target))
      ) {
        return;
      }
      onDismissRef.current('pointerdown');
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if (overlayStack[overlayStack.length - 1] !== token) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        onDismissRef.current('escape');
        return;
      }
      if (e.key === 'Tab') {
        onDismissRef.current('tab');
        return;
      }
      onKeyDownRef.current?.(e);
    };

    const handleScroll = (e: Event) => {
      const scrollEl = scrollContainerRef?.current;
      if (scrollEl && e.target instanceof Node && scrollEl.contains(e.target)) {
        return;
      }
      onDismissRef.current('scroll');
    };

    const handleResize = () => onDismissRef.current('resize');
    const handleBlur = () => onDismissRef.current('blur');

    window.addEventListener('pointerdown', handlePointerDown, true);
    window.addEventListener('keydown', handleKeyDown, true);
    window.addEventListener('scroll', handleScroll, true);
    window.addEventListener('resize', handleResize);
    if (dismissOnWindowBlur) {
      window.addEventListener('blur', handleBlur);
    }

    return () => {
      window.removeEventListener('pointerdown', handlePointerDown, true);
      window.removeEventListener('keydown', handleKeyDown, true);
      window.removeEventListener('scroll', handleScroll, true);
      window.removeEventListener('resize', handleResize);
      if (dismissOnWindowBlur) {
        window.removeEventListener('blur', handleBlur);
      }
      const idx = overlayStack.lastIndexOf(token);
      if (idx >= 0) overlayStack.splice(idx, 1);
    };
  }, [open, label, scrollContainerRef, dismissOnWindowBlur]);
}

