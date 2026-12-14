import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { AddonNamePreference, AddonSummary } from '../../../api/ipc';
import { extractWorkshopIdInput } from '../../../utils/format';
import { Dialog, Switch, TextField } from '../../m3/primitives';
import { AddonPicker } from './AddonPicker';
import { submitOnEnter, useSelectionSet } from './dialogHelpers';
import { DialogFooter } from './dialogPrimitives';

export function ManualBundleDialog({
  open,
  preselectedIds,
  addons,
  namePreference = 'workshop_title',
  busy,
  onClose,
  onCreate,
}: {
  open: boolean;
  preselectedIds?: string[];
  addons: AddonSummary[];
  namePreference?: AddonNamePreference;
  busy: boolean;
  onClose: () => void;
  onCreate: (name: string, memberAddonIds: string[]) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState('');
  const selection = useSelectionSet(() => preselectedIds ?? []);
  const canSubmit = !busy && Boolean(name.trim()) && selection.selectedIds.size > 0;
  const handleCreate = () => {
    if (!canSubmit) return;
    void onCreate(name.trim(), Array.from(selection.selectedIds));
  };

  return (
    <Dialog
      open={open}
      wide
      title={t('organize.newBundle')}
      onClose={busy ? () => {} : onClose}
      actions={
        <DialogFooter
          confirmLabel={t('common.create')}
          cancelDisabled={busy}
          confirmDisabled={!canSubmit}
          onCancel={onClose}
          onConfirm={handleCreate}
        />
      }
    >
      <TextField
        label={t('organize.bundleName')}
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={submitOnEnter(canSubmit, handleCreate)}
        autoFocus
      />
      <AddonPicker
        addons={addons}
        namePreference={namePreference}
        selection={selection}
      />
    </Dialog>
  );
}

export function TrackCollectionDialog({
  open,
  busy,
  onClose,
  onTrack,
}: {
  open: boolean;
  busy: boolean;
  onClose: () => void;
  onTrack: (collectionId: string, autoSync: boolean) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [raw, setRaw] = useState('');
  const [autoSync, setAutoSync] = useState(true);

  const parsedId = extractWorkshopIdInput(raw);
  const canSubmit = !busy && Boolean(parsedId);
  const handleTrack = () => {
    if (parsedId && !busy) void onTrack(parsedId, autoSync);
  };

  return (
    <Dialog
      open={open}
      title={t('organize.newCollection')}
      onClose={busy ? () => {} : onClose}
      actions={
        <DialogFooter
          confirmLabel={t('common.confirm')}
          cancelDisabled={busy}
          confirmDisabled={!canSubmit}
          onCancel={onClose}
          onConfirm={handleTrack}
        />
      }
    >
      <TextField
        label={t('organize.collectionInput')}
        value={raw}
        onChange={(e) => setRaw(e.target.value)}
        onKeyDown={submitOnEnter(canSubmit, handleTrack)}
        autoFocus
      />
      <div className="l4a-setting-row">
        <span className="md-body-medium">{t('organize.autoSync')}</span>
        <Switch checked={autoSync} label={t('organize.autoSync')} onChange={setAutoSync} />
      </div>
    </Dialog>
  );
}
