import { useState, type ChangeEvent, type CSSProperties } from 'react';

export interface BoundedIntInputProps {
  id?: string;
  ariaLabel?: string;
  value: number;
  min: number;
  max: number;
  style?: CSSProperties;
  onChange: (next: number) => void;
}

export function BoundedIntInput({
  id,
  ariaLabel,
  value,
  min,
  max,
  style,
  onChange,
}: BoundedIntInputProps) {
  const [edit, setEdit] = useState<{ raw: string; base: number } | null>(null);
  const displayed = edit !== null && edit.base === value ? edit.raw : String(value);

  const handleChange = (e: ChangeEvent<HTMLInputElement>) => {
    const raw = e.target.value;
    if (/^\d+$/.test(raw.trim())) {
      const parsed = Number.parseInt(raw.trim(), 10);
      if (Number.isFinite(parsed) && parsed >= min && parsed <= max) {
        setEdit({ raw, base: parsed });
        if (parsed !== value) onChange(parsed);
        return;
      }
    }
    setEdit({ raw, base: value });
  };

  const handleBlur = () => {
    if (edit !== null && edit.base === value) {
      const trimmed = edit.raw.trim();
      if (/^\d+$/.test(trimmed)) {
        const clamped = Math.min(max, Math.max(min, Number.parseInt(trimmed, 10)));
        if (clamped !== value) onChange(clamped);
      }
    }
    setEdit(null);
  };

  return (
    <input
      id={id}
      aria-label={ariaLabel}
      type="text"
      inputMode="numeric"
      className="cat-input cat-mono"
      style={style}
      value={displayed}
      onChange={handleChange}
      onBlur={handleBlur}
    />
  );
}
