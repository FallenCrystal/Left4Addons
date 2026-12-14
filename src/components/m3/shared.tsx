import type { CSSProperties, ReactNode } from 'react';
import { ChevronLeft, ChevronRight } from 'lucide-react';
import { IconButton } from './primitives/actions';
import { usePrimitiveLabel } from './primitives/labels';

export interface KvGridItem {
  key: string;
  label: ReactNode;
  value: ReactNode;
  mono?: boolean;
  selectable?: boolean;
  fullWidth?: boolean;
  valueStyle?: CSSProperties;
}

export interface KvGridProps {
  items: readonly KvGridItem[];
  className?: string;
  style?: CSSProperties;
}

export function KvGrid({ items, className = '', style }: KvGridProps) {
  return (
    <div className={`l4a-kv-grid ${className}`.trim()} style={style}>
      {items.map((item) => (
        <div
          key={item.key}
          className="l4a-kv-item"
          style={item.fullWidth ? { gridColumn: '1 / -1' } : undefined}
        >
          <span className="l4a-kv-label">{item.label}</span>
          <span
            className={`l4a-kv-value${item.mono ? ' md-mono' : ''}${item.selectable ? ' selectable' : ''}`}
            style={item.valueStyle}
          >
            {item.value}
          </span>
        </div>
      ))}
    </div>
  );
}

export interface CalloutProps {
  tone?: 'default' | 'error' | 'info' | 'warning' | 'success';
  icon?: ReactNode;
  role?: 'status' | 'alert';
  className?: string;
  style?: CSSProperties;
  children: ReactNode;
}

export function Callout({
  tone,
  icon,
  role,
  className = '',
  style,
  children,
}: CalloutProps) {
  return (
    <div
      className={`l4a-callout ${className}`.trim()}
      data-tone={tone}
      role={role}
      style={style}
    >
      {icon}
      {children}
    </div>
  );
}

export interface PaginationBarProps {
  page: number;
  totalPages: number;
  label: ReactNode;
  summary?: ReactNode;
  disabled?: boolean;
  prevLabel?: string;
  nextLabel?: string;
  className?: string;
  style?: CSSProperties;
  onPageChange: (nextPage: number) => void;
}

export function PaginationBar({
  page,
  totalPages,
  label,
  summary,
  disabled = false,
  prevLabel,
  nextLabel,
  className = '',
  style,
  onPageChange,
}: PaginationBarProps) {
  const resolvedPrev = usePrimitiveLabel('common.previous', prevLabel);
  const resolvedNext = usePrimitiveLabel('common.next', nextLabel);

  const prevButton = (
    <IconButton
      variant="outlined"
      label={resolvedPrev}
      disabled={disabled || page <= 1}
      onClick={() => onPageChange(Math.max(1, page - 1))}
    >
      <ChevronLeft size={18} />
    </IconButton>
  );

  const nextButton = (
    <IconButton
      variant="outlined"
      label={resolvedNext}
      disabled={disabled || page >= totalPages}
      onClick={() => onPageChange(Math.min(totalPages, page + 1))}
    >
      <ChevronRight size={18} />
    </IconButton>
  );

  if (summary !== undefined) {
    return (
      <div
        className={`l4a-row-wrap ${className}`.trim()}
        style={{ justifyContent: 'space-between', ...style }}
      >
        {summary}
        <div className="l4a-row-wrap" style={{ gap: 12 }}>
          {prevButton}
          <span className="md-label-large">{label}</span>
          {nextButton}
        </div>
      </div>
    );
  }

  return (
    <div
      className={`l4a-row-wrap ${className}`.trim()}
      style={{ justifyContent: 'center', marginTop: 20, gap: 12, ...style }}
    >
      {prevButton}
      <span className="md-label-large">{label}</span>
      {nextButton}
    </div>
  );
}
