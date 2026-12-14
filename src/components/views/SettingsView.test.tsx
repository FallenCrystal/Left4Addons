import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { RenameRuleConfig } from '../../api/ipc';
import { createInitialSnapshot } from '../../api/preview/fixtures';
import i18n, { setAppLanguage } from '../../i18n';
import { BatchRenameDialog } from '../overlays/RenameDialog';
import { SettingsView, type SettingsViewProps } from './SettingsView';

const NOOP = () => {};
const NOOP_ASYNC_NULL = async () => null;

function buildSettingsElement(overrides: Partial<SettingsViewProps> = {}) {
  const baseConfig = createInitialSnapshot().config;
  return (
    <SettingsView
      config={baseConfig}
      hostOs="linux"
      section="rename"
      onSectionChange={NOOP}
      steamCaps={null}
      checkingSteamCaps={false}
      busy={false}
      themePref={{ mode: 'system', seed: 'sage' }}
      language="en"
      onSaveConfig={async (next) => next}
      onDetectPath={NOOP_ASYNC_NULL}
      onOpenInFileManager={NOOP}
      onRefreshSteamCaps={NOOP}
      onChangeTheme={NOOP}
      onChangeLanguage={NOOP}
      onNotify={NOOP}
      {...overrides}
    />
  );
}

function buildBatchRenameElement(
  hostOs: string,
  initialRules: RenameRuleConfig,
  onPreview: (rules: RenameRuleConfig, addonIds?: string[]) => Promise<never[]>,
  key?: string,
) {
  return (
    <BatchRenameDialog
      key={key}
      open
      addonIds={['ws:1']}
      initialRules={initialRules}
      hostOs={hostOs}
      busy={false}
      onPreview={onPreview}
      onConfirm={async () => {}}
      onClose={NOOP}
    />
  );
}

describe('Rename path limit settings and BatchRenameDialog', () => {
  beforeEach(async () => {
    setAppLanguage('en');
    await i18n.changeLanguage('en');
  });

  afterEach(async () => {
    setAppLanguage('en');
    await i18n.changeLanguage('en');
    cleanup();
  });

  it('locks the Linux UTF-8 path limit switch ON on non-Windows and allows toggling on Windows', () => {
    const baseSnapshot = createInitialSnapshot();
    const winConfig = {
      ...baseSnapshot.config,
      renameRules: { ...baseSnapshot.config.renameRules, measureUtf8PathLimit: false },
    };

    const { rerender } = render(buildSettingsElement({ config: winConfig, hostOs: 'linux' }));
    const linuxSwitch = screen.getByRole('switch', {
      name: 'Measure Path Limit as Linux UTF-8',
    }) as HTMLButtonElement;
    expect(linuxSwitch.getAttribute('aria-checked')).toBe('true');
    expect(linuxSwitch.disabled).toBe(true);

    rerender(buildSettingsElement({ config: winConfig, hostOs: 'windows' }));
    const winSwitch = screen.getByRole('switch', {
      name: 'Measure Path Limit as Linux UTF-8',
    }) as HTMLButtonElement;
    expect(winSwitch.getAttribute('aria-checked')).toBe('false');
    expect(winSwitch.disabled).toBe(false);
    fireEvent.click(winSwitch);
    expect(winSwitch.getAttribute('aria-checked')).toBe('true');
  });

  it('supports customizable preview sample, hides trim toggle, and blocks saving too-small max length', () => {
    const onSaveConfig = vi.fn(async (next) => next);
    render(buildSettingsElement({ onSaveConfig }));

    expect(screen.queryByRole('switch', { name: 'Trim Whitespace' })).toBeNull();
    for (const label of ['Fullwidth to Halfwidth', 'Replace "." with "_"', 'Strip Non-ASCII Chars']) {
      expect(screen.getByRole('switch', { name: label })).toBeTruthy();
    }

    fireEvent.change(screen.getByLabelText('Sample Title'), {
      target: { value: '  Custom：v1.2  ' },
    });
    expect(screen.getByText('[2814104912] [Campaigns] Custom_v1_2.vpk')).toBeTruthy();

    const maxLenInput = screen.getByLabelText('Max Length (0 = none)');
    fireEvent.change(maxLenInput, { target: { value: '5' } });
    expect(screen.getByRole('alert').textContent).toContain('at least 10 characters');

    const saveBtn = screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    fireEvent.click(saveBtn);
    expect(onSaveConfig).not.toHaveBeenCalled();

    fireEvent.change(maxLenInput, { target: { value: '20' } });
    expect(screen.queryByRole('alert')).toBeNull();
    expect((screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(
      false,
    );
  });

  it('disables the UTF-8 chip in BatchRenameDialog on non-Windows and allows toggling on Windows', async () => {
    const initialRules = {
      ...createInitialSnapshot().config.renameRules,
      measureUtf8PathLimit: false,
    };
    const onPreview = vi.fn(async () => []);

    const { rerender } = render(buildBatchRenameElement('linux', initialRules, onPreview));
    const linuxChip = screen.getByRole('button', {
      name: 'Measure Path Limit as Linux UTF-8',
    }) as HTMLButtonElement;
    expect(linuxChip.disabled).toBe(true);
    expect(linuxChip.dataset.selected).toBe('true');
    expect(onPreview).toHaveBeenCalledWith(
      expect.objectContaining({ measureUtf8PathLimit: true }),
      ['ws:1'],
    );

    onPreview.mockClear();
    rerender(buildBatchRenameElement('windows', initialRules, onPreview, 'win'));
    const winChip = screen.getByRole('button', {
      name: 'Measure Path Limit as Linux UTF-8',
    }) as HTMLButtonElement;
    expect(winChip.disabled).toBe(false);
    expect(winChip.dataset.selected).toBe('false');
    fireEvent.click(winChip);
    expect(winChip.dataset.selected).toBe('true');
    expect(onPreview).toHaveBeenLastCalledWith(
      expect.objectContaining({ measureUtf8PathLimit: true }),
      ['ws:1'],
    );
  });
});
