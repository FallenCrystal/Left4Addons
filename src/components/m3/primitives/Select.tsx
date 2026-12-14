import type { CSSProperties, KeyboardEvent as ReactKeyboardEvent, ReactNode } from 'react';
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown } from 'lucide-react';
import { overlayStack } from './modalBehavior';

export interface SelectOption<T extends string> {
  value: T;
  label: string;
  count?: number;
  icon?: ReactNode;
  disabled?: boolean;
}

export interface SelectProps<T extends string> {
  value: T;
  options: SelectOption<T>[];
  onChange: (next: T) => void;
  ariaLabel?: string;
  icon?: ReactNode;
  variant?: 'outlined' | 'filter';
  active?: boolean;
  align?: 'start' | 'end';
  disabled?: boolean;
  className?: string;
}

export function Select<T extends string>({
  value,
  options,
  onChange,
  ariaLabel,
  icon,
  variant = 'outlined',
  active = false,
  align = 'end',
  disabled = false,
  className = '',
}: SelectProps<T>) {
  const [open, setOpen] = useState(false);
  if (disabled && open) {
    setOpen(false);
  }
  const isOpen = open && !disabled;
  const selectedIndex = options.findIndex((opt) => opt.value === value);
  const [activeIndex, setActiveIndex] = useState<number>(() => Math.max(0, selectedIndex));
  const [menuStyle, setMenuStyle] = useState<CSSProperties>({ left: -9999, top: -9999 });
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const listboxId = useId();

  useLayoutEffect(() => {
    if (!isOpen || !triggerRef.current || !menuRef.current) return;
    const triggerRect = triggerRef.current.getBoundingClientRect();
    const menuEl = menuRef.current;
    const margin = 8;
    const gap = 4;
    const vw = window.innerWidth || 1024;
    const vh = window.innerHeight || 768;

    const minFloor = align === 'start' ? 192 : 168;
    const maxAllowedWidth = Math.max(
      120,
      Math.min(Math.max(280, Math.ceil(triggerRect.width)), vw - margin * 2),
    );
    const minWidth = Math.min(Math.max(triggerRect.width, minFloor), maxAllowedWidth);
    menuEl.style.minWidth = '0px';
    menuEl.style.maxWidth = `${maxAllowedWidth}px`;
    const naturalWidth = menuEl.offsetWidth;
    menuEl.style.minWidth = `${minWidth}px`;
    const measuredWidth = Math.min(
      Math.max(naturalWidth || minWidth, minWidth),
      maxAllowedWidth,
    );

    const preferredLeft = align === 'start' ? triggerRect.left : triggerRect.right - measuredWidth;
    const left = Math.max(margin, Math.min(vw - measuredWidth - margin, preferredLeft));

    const maxCap = vh <= 600 ? 232 : 280;
    const spaceBelow = vh - triggerRect.bottom - margin - gap;
    const spaceAbove = triggerRect.top - margin - gap;
    const openAbove = spaceBelow < 140 && spaceAbove > spaceBelow;
    const chosenSpace = openAbove ? spaceAbove : spaceBelow;
    const maxHeight = Math.max(96, Math.min(maxCap, Math.floor(chosenSpace)));
    const renderedHeight = Math.min(menuEl.scrollHeight || maxHeight, maxHeight);
    const top = openAbove
      ? Math.max(margin, triggerRect.top - gap - renderedHeight)
      : Math.max(margin, Math.min(vh - margin - Math.min(renderedHeight, 96), triggerRect.bottom + gap));

    setMenuStyle({
      left,
      top,
      minWidth,
      maxWidth: maxAllowedWidth,
      maxHeight,
      transformOrigin: `${openAbove ? 'bottom' : 'top'} ${align === 'start' ? 'left' : 'right'}`,
    });
  }, [isOpen, align, options]);

  useEffect(() => {
    if (!isOpen) return;
    const token = Symbol('select');
    overlayStack.push(token);
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node;
      if (!rootRef.current?.contains(target) && !menuRef.current?.contains(target)) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Tab') {
        setOpen(false);
        return;
      }
      if (overlayStack[overlayStack.length - 1] !== token) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    const onResize = () => setOpen(false);
    const onScroll = (e: Event) => {
      if (menuRef.current && e.target instanceof Node && menuRef.current.contains(e.target)) {
        return;
      }
      setOpen(false);
    };
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('resize', onResize);
    window.addEventListener('scroll', onScroll, true);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('resize', onResize);
      window.removeEventListener('scroll', onScroll, true);
      const idx = overlayStack.lastIndexOf(token);
      if (idx >= 0) overlayStack.splice(idx, 1);
    };
  }, [isOpen]);

  const findNextEnabledIndex = (start: number, delta: 1 | -1): number => {
    if (options.length === 0) return -1;
    let idx = start;
    for (let i = 0; i < options.length; i += 1) {
      idx = (idx + delta + options.length) % options.length;
      if (!options[idx]?.disabled) return idx;
    }
    return start;
  };

  const initialActiveIndex = () =>
    selectedIndex >= 0 && !options[selectedIndex]?.disabled
      ? selectedIndex
      : Math.max(0, findNextEnabledIndex(-1, 1));

  const handleTriggerKeyDown = (e: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (disabled || options.length === 0) return;

    if (!isOpen) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        setActiveIndex(initialActiveIndex());
        setOpen(true);
      }
      return;
    }

    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setActiveIndex((curr) => findNextEnabledIndex(curr, 1));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setActiveIndex((curr) => findNextEnabledIndex(curr, -1));
    } else if (e.key === 'Home') {
      e.preventDefault();
      setActiveIndex(findNextEnabledIndex(options.length - 1, 1));
    } else if (e.key === 'End') {
      e.preventDefault();
      setActiveIndex(findNextEnabledIndex(0, -1));
    } else if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      const target = options[activeIndex];
      if (target && !target.disabled) {
        onChange(target.value);
        setOpen(false);
      }
    }
  };

  const selectedOption = selectedIndex >= 0 ? options[selectedIndex] : undefined;
  const activeOption = options[activeIndex];

  useEffect(() => {
    if (!isOpen || activeIndex < 0) return;
    const el = document.getElementById(`${listboxId}-opt-${activeIndex}`);
    el?.scrollIntoView?.({ block: 'nearest' });
  }, [isOpen, activeIndex, listboxId]);

  const menuNode = isOpen ? (
    <div
      ref={menuRef}
      id={listboxId}
      role="listbox"
      aria-label={ariaLabel}
      className="md-select-menu"
      style={menuStyle}
      onMouseDown={(e) => {
        if (e.target !== e.currentTarget) {
          e.preventDefault();
        }
      }}
    >
      {options.map((opt, idx) => {
        const isSelected = opt.value === value;
        return (
          <button
            key={opt.value}
            id={`${listboxId}-opt-${idx}`}
            type="button"
            role="option"
            tabIndex={-1}
            aria-selected={isSelected}
            disabled={opt.disabled}
            className="md-select-option"
            data-selected={isSelected ? 'true' : 'false'}
            data-highlighted={idx === activeIndex ? 'true' : 'false'}
            onMouseEnter={() => {
              if (!opt.disabled) setActiveIndex(idx);
            }}
            onClick={() => {
              if (disabled || opt.disabled) return;
              onChange(opt.value);
              setOpen(false);
              triggerRef.current?.focus();
            }}
          >
            <span className="md-select-option-check" aria-hidden="true">
              {isSelected ? <Check size={15} strokeWidth={2.5} /> : opt.icon}
            </span>
            <span className="md-select-option-label">{opt.label}</span>
            {opt.count !== undefined && (
              <span className="md-select-option-count">{opt.count}</span>
            )}
          </button>
        );
      })}
    </div>
  ) : null;

  return (
    <div
      ref={rootRef}
      className={`md-select ${className}`.trim()}
      data-open={isOpen ? 'true' : 'false'}
      data-variant={variant}
      data-active={active ? 'true' : 'false'}
      data-align={align}
    >
      <button
        ref={triggerRef}
        type="button"
        role="combobox"
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={isOpen}
        aria-controls={listboxId}
        aria-activedescendant={
          isOpen && activeOption ? `${listboxId}-opt-${activeIndex}` : undefined
        }
        data-tooltip={variant === 'filter' && active && selectedOption ? selectedOption.label : undefined}
        disabled={disabled}
        className="md-select-trigger"
        onClick={() => {
          if (disabled) return;
          if (!isOpen) {
            setActiveIndex(initialActiveIndex());
          }
          setOpen(!isOpen);
        }}
        onKeyDown={handleTriggerKeyDown}
      >
        {variant === 'filter' && active ? (
          <Check size={14} strokeWidth={2.4} aria-hidden="true" />
        ) : (
          icon
        )}
        <span className="md-select-value">{selectedOption?.label ?? value}</span>
        {variant === 'filter' && active && selectedOption?.count !== undefined && (
          <span className="md-segmented-count">{selectedOption.count}</span>
        )}
        <ChevronDown size={15} className="md-select-caret" aria-hidden="true" />
      </button>

      {menuNode && typeof document !== 'undefined' ? createPortal(menuNode, document.body) : menuNode}
    </div>
  );
}
