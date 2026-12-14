import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Check } from 'lucide-react';
import { Button } from '../../m3/primitives';
import { FOLDER_COLORS } from './dialogHelpers';

export function OptionCardGroup<T extends string>({
  value,
  options,
  singleColumn = false,
  onChange,
}: {
  value: T;
  options: Array<{ value: T; label: string; description: string; icon?: ReactNode }>;
  singleColumn?: boolean;
  onChange: (next: T) => void;
}) {
  return (
    <div
      className="l4a-mode-grid"
      style={singleColumn ? { gridTemplateColumns: '1fr' } : undefined}
    >
      {options.map((opt) => {
        const active = value === opt.value;
        return (
          <button
            key={opt.value}
            type="button"
            className="l4a-mode-option"
            aria-pressed={active}
            data-selected={active ? 'true' : 'false'}
            onClick={() => onChange(opt.value)}
          >
            {opt.icon ? (
              <div className="l4a-row-wrap" style={{ gap: 6 }}>
                {opt.icon}
                <span className="md-label-large">{opt.label}</span>
              </div>
            ) : (
              <span className="md-label-large">{opt.label}</span>
            )}
            <span className="md-body-small l4a-mode-desc">{opt.description}</span>
          </button>
        );
      })}
    </div>
  );
}

export function ColorSwatchGrid({
  value,
  colors = FOLDER_COLORS,
  onChange,
}: {
  value: string;
  colors?: readonly string[];
  onChange: (hex: string) => void;
}) {
  const palette =
    value && !colors.some((c) => c.toLowerCase() === value.toLowerCase())
      ? [value, ...colors]
      : colors;

  return (
    <div className="l4a-color-swatches">
      {palette.map((hex) => {
        const selected = value.toLowerCase() === hex.toLowerCase();
        return (
          <button
            key={hex}
            type="button"
            className="l4a-swatch"
            style={{ backgroundColor: hex }}
            aria-pressed={selected}
            data-selected={selected ? 'true' : 'false'}
            aria-label={hex}
            onClick={() => onChange(hex)}
          >
            {selected && <Check size={15} strokeWidth={2.8} />}
          </button>
        );
      })}
    </div>
  );
}

export function DialogFooter({
  cancelLabel,
  confirmLabel,
  cancelDisabled = false,
  confirmDisabled = false,
  confirmTone = 'default',
  extraActions,
  onCancel,
  onConfirm,
}: {
  cancelLabel?: string;
  confirmLabel: string;
  cancelDisabled?: boolean;
  confirmDisabled?: boolean;
  confirmTone?: 'default' | 'error';
  extraActions?: ReactNode;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <Button variant="text" disabled={cancelDisabled} onClick={onCancel}>
        {cancelLabel ?? t('common.cancel')}
      </Button>
      {extraActions}
      <Button
        variant="filled"
        tone={confirmTone}
        disabled={confirmDisabled}
        onClick={onConfirm}
      >
        {confirmLabel}
      </Button>
    </>
  );
}
