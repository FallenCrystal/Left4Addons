import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n, { setAppLanguage } from '../../i18n';
import { createInitialSnapshot } from '../../api/preview/fixtures';
import { BatchRenameDialog } from '../overlays/RenameDialog';
import { SettingsView } from './SettingsView';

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

    const { rerender } = render(
      <SettingsView
        config={winConfig}
        hostOs="linux"
        section="rename"
        onSectionChange={() => {}}
        steamCaps={null}
        checkingSteamCaps={false}
        busy={false}
        themePref={{ mode: 'system', seed: 'sage' }}
        language="en"
        onSaveConfig={async () => winConfig}
        onDetectPath={async () => null}
        onOpenInFileManager={() => {}}
        onRefreshSteamCaps={() => {}}
        onChangeTheme={() => {}}
        onChangeLanguage={() => {}}
        onNotify={() => {}}
      />,
    );

    const linuxSwitch = screen.getByRole('switch', {
      name: 'Measure Path Limit as Linux UTF-8',
    });
    expect(linuxSwitch.getAttribute('aria-checked')).toBe('true');
    expect((linuxSwitch as HTMLButtonElement).disabled).toBe(true);

    rerender(
      <SettingsView
        config={winConfig}
        hostOs="windows"
        section="rename"
        onSectionChange={() => {}}
        steamCaps={null}
        checkingSteamCaps={false}
        busy={false}
        themePref={{ mode: 'system', seed: 'sage' }}
        language="en"
        onSaveConfig={async () => winConfig}
        onDetectPath={async () => null}
        onOpenInFileManager={() => {}}
        onRefreshSteamCaps={() => {}}
        onChangeTheme={() => {}}
        onChangeLanguage={() => {}}
        onNotify={() => {}}
      />,
    );

    const winSwitch = screen.getByRole('switch', {
      name: 'Measure Path Limit as Linux UTF-8',
    });
    expect(winSwitch.getAttribute('aria-checked')).toBe('false');
    expect((winSwitch as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(winSwitch);
    expect(winSwitch.getAttribute('aria-checked')).toBe('true');
  });

  it('supports customizable preview sample, hides trim toggle, and blocks saving too-small max length', () => {
    const baseSnapshot = createInitialSnapshot();
    const onSaveConfig = vi.fn(async (next) => next);

    render(
      <SettingsView
        config={baseSnapshot.config}
        hostOs="linux"
        section="rename"
        onSectionChange={() => {}}
        steamCaps={null}
        checkingSteamCaps={false}
        busy={false}
        themePref={{ mode: 'system', seed: 'sage' }}
        language="en"
        onSaveConfig={onSaveConfig}
        onDetectPath={async () => null}
        onOpenInFileManager={() => {}}
        onRefreshSteamCaps={() => {}}
        onChangeTheme={() => {}}
        onChangeLanguage={() => {}}
        onNotify={() => {}}
      />,
    );

    expect(screen.queryByRole('switch', { name: 'Trim Whitespace' })).toBeNull();
    expect(screen.getByRole('switch', { name: 'Fullwidth to Halfwidth' })).toBeTruthy();
    expect(screen.getByRole('switch', { name: 'Replace "." with "_"' })).toBeTruthy();
    expect(screen.getByRole('switch', { name: 'Strip Non-ASCII Chars' })).toBeTruthy();

    const titleInput = screen.getByLabelText('Sample Title') as HTMLInputElement;
    fireEvent.change(titleInput, { target: { value: '  Custom：v1.2  ' } });
    expect(screen.getByText('[2814104912] [Campaigns] Custom_v1_2.vpk')).toBeTruthy();

    const maxLenInput = screen.getByLabelText('Max Length (0 = none)') as HTMLInputElement;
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
    const baseSnapshot = createInitialSnapshot();
    const initialRules = {
      ...baseSnapshot.config.renameRules,
      measureUtf8PathLimit: false,
    };
    const onPreview = vi.fn(async () => []);

    const { rerender } = render(
      <BatchRenameDialog
        open
        addonIds={['ws:1']}
        initialRules={initialRules}
        hostOs="linux"
        busy={false}
        onPreview={onPreview}
        onConfirm={async () => {}}
        onClose={() => {}}
      />,
    );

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
    rerender(
      <BatchRenameDialog
        key="win"
        open
        addonIds={['ws:1']}
        initialRules={initialRules}
        hostOs="windows"
        busy={false}
        onPreview={onPreview}
        onConfirm={async () => {}}
        onClose={() => {}}
      />,
    );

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
