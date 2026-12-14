import type { ReactNode } from 'react';
import { SettingRow } from '../../m3/SettingPrimitives';
import { Switch } from '../../m3/primitives';

export {
  FloatingSaveBar,
  NumberStepper,
  NumericTextField,
  SettingRow,
  type FloatingSaveBarProps,
  type NumberStepperProps,
  type NumericTextFieldProps,
  type SettingRowProps,
} from '../../m3/SettingPrimitives';

export function SettingSwitchRow({
  label,
  hint,
  checked,
  disabled,
  alignTop,
  onChange,
}: {
  label: string;
  hint?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  alignTop?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <SettingRow label={label} hint={hint} alignTop={alignTop}>
      <Switch checked={checked} disabled={disabled} label={label} onChange={onChange} />
    </SettingRow>
  );
}
