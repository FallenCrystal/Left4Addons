import { useState, type ReactNode } from 'react';
import { Button } from './primitives/actions';
import { TextField } from './primitives/inputs';
import { usePrimitiveLabel } from './primitives/labels';

export interface SettingRowProps {
  label: ReactNode;
  hint?: ReactNode;
  wrap?: boolean;
  alignTop?: boolean;
  children: ReactNode;
}

export function SettingRow({ label, hint, wrap = false, alignTop = false, children }: SettingRowProps) {
  const titleNode = typeof label === 'string' || typeof label === 'number'
    ? <span className="md-title-small">{label}</span>
    : label;

  return (
    <div className={alignTop ? 'l4a-setting-row l4a-setting-row-top' : 'l4a-setting-row'} style={wrap ? { flexWrap: 'wrap' } : undefined}>
      {hint ? (
        <div className="l4a-setting-row-copy">
          {titleNode}
          <span className="md-body-small l4a-setting-hint">{hint}</span>
        </div>
      ) : titleNode}
      {children}
    </div>
  );
}

export interface NumberStepperProps {
  value: number;
  min: number;
  max: number;
  step?: number;
  disabled?: boolean;
  onChange: (next: number) => void;
}

export function NumberStepper({ value, min, max, step = 1, disabled = false, onChange }: NumberStepperProps) {
  return (
    <div className="l4a-row-wrap">
      <Button variant="outlined" size="sm" disabled={disabled || value <= min} onClick={() => onChange(Math.max(min, value - step))}>−</Button>
      <span className="md-title-medium md-mono" style={{ minWidth: 28, textAlign: 'center' }}>{value}</span>
      <Button variant="outlined" size="sm" disabled={disabled || value >= max} onClick={() => onChange(Math.min(max, value + step))}>+</Button>
    </div>
  );
}

export interface FloatingSaveBarProps {
  mounted: boolean;
  dirty: boolean;
  disabled?: boolean;
  saveDisabled?: boolean;
  title?: string;
  cancelLabel?: string;
  saveLabel: string;
  onDiscard: () => void;
  onSave: () => void;
}

export function FloatingSaveBar({
  mounted, dirty, disabled = false, saveDisabled = false, title, cancelLabel, saveLabel, onDiscard, onSave,
}: FloatingSaveBarProps) {
  const resolvedTitle = usePrimitiveLabel('settings.unsavedChanges', title);
  const resolvedCancelLabel = usePrimitiveLabel('common.cancel', cancelLabel);
  if (!mounted) return null;

  return (
    <div className="l4a-settings-save-bar" role="region" aria-label={resolvedTitle} data-state={dirty ? 'open' : 'closing'}>
      <span className="l4a-settings-save-dot" aria-hidden="true" />
      <span className="md-label-large">{resolvedTitle}</span>
      <div className="l4a-spacer" />
      <Button variant="text" size="sm" disabled={disabled || !dirty} onClick={onDiscard}>{resolvedCancelLabel}</Button>
      <Button variant="filled" size="sm" disabled={disabled || !dirty || saveDisabled} onClick={onSave}>{saveLabel}</Button>
    </div>
  );
}

const NUMERIC_PATTERNS = { int: /^-?\d+$/, dec: /^-?(?:\d+(?:\.\d+)?|\.\d+)$/ };

function normalizeNumeric(parsed: number, integer: boolean): number {
  if (integer) return Math.round(parsed);
  const rounded = Number(parsed.toFixed(4));
  return Object.is(rounded, -0) ? 0 : rounded;
}

function clampNumber(raw: string, fallback: number, min: number, max: number, integer: boolean): number {
  const trimmed = raw.trim();
  const pattern = integer ? NUMERIC_PATTERNS.int : NUMERIC_PATTERNS.dec;
  if (!pattern.test(trimmed)) return fallback;
  const parsed = Number.parseFloat(trimmed);
  if (!Number.isFinite(parsed)) return fallback;
  return normalizeNumeric(Math.min(max, Math.max(min, parsed)), integer);
}

export interface NumericTextFieldProps {
  id?: string;
  label: string;
  value: number;
  min: number;
  max: number;
  integer?: boolean;
  disabled?: boolean;
  placeholder?: string;
  className?: string;
  hint?: ReactNode;
  onCommit: (next: number) => void;
}

export function NumericTextField({
  id, label, value, min, max, integer = false, disabled = false, placeholder, className, hint, onCommit,
}: NumericTextFieldProps) {
  const [focused, setFocused] = useState(false);
  const [draftText, setDraftText] = useState<string | null>(null);
  const [trackedValue, setTrackedValue] = useState(value);

  if (trackedValue !== value) {
    setTrackedValue(value);
    if (!focused && draftText !== null) setDraftText(null);
  }

  const commitClamped = (clearDraft: boolean) => {
    if (draftText === null) return;
    const clamped = clampNumber(draftText, value, min, max, integer);
    setDraftText(clearDraft ? null : String(clamped));
    setTrackedValue(clamped);
    if (clamped !== value) onCommit(clamped);
  };

  return (
    <TextField
      id={id} label={label} type="text" inputMode={integer ? 'numeric' : 'decimal'}
      disabled={disabled} placeholder={placeholder} className={className} hint={hint}
      value={draftText ?? String(value)}
      onFocus={() => { setFocused(true); setDraftText((curr) => curr ?? String(value)); }}
      onChange={(e) => {
        const raw = e.target.value;
        setDraftText(raw);
        const trimmed = raw.trim();
        const pattern = integer ? NUMERIC_PATTERNS.int : NUMERIC_PATTERNS.dec;
        if (pattern.test(trimmed)) {
          const parsed = Number.parseFloat(trimmed);
          if (Number.isFinite(parsed) && parsed >= min && parsed <= max) {
            const normalized = normalizeNumeric(parsed, integer);
            setTrackedValue(normalized);
            if (normalized !== value) onCommit(normalized);
          }
        }
      }}
      onKeyDown={(e) => { if (e.key === 'Enter') commitClamped(false); }}
      onBlur={() => { setFocused(false); commitClamped(true); }}
    />
  );
}
