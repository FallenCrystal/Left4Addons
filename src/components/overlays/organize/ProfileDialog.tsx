import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Sparkles } from 'lucide-react';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  LoadoutProfile,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { resolveLibraryAddonCardFilter } from '../../../utils/contentFilter';
import { Button, Dialog, FilterChip, TextField } from '../../m3/primitives';
import {
  buildCohesiveFolderLookup,
  buildFlatFolderOptions,
  collectDescendantFolderIds,
} from '../../views/organize/treeHelpers';
import { AddonPicker } from './AddonPicker';
import { submitOnEnter, useSelectionSet } from './dialogHelpers';
import { DialogFooter } from './dialogPrimitives';

export function ProfileDialog({
  open,
  initial,
  addons,
  bundles,
  folders = [],
  namePreference = 'workshop_title',
  busy,
  onClose,
  onSave,
}: {
  open: boolean;
  initial: LoadoutProfile | null;
  addons: AddonSummary[];
  bundles?: BundleRecord[];
  folders?: AddonFolder[];
  namePreference?: AddonNamePreference;
  busy: boolean;
  onClose: () => void;
  onSave: (profile: LoadoutProfile) => Promise<void>;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { allLoadingAddons, allLoadingIds, visibleLoadingIds } = useMemo(() => {
    const all = addons.filter((a) => a.installState === 'installed' && a.primaryDir === 'loading');
    const visible = new Set<string>();
    for (const a of all) {
      if (!resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard) visible.add(a.id);
    }
    return {
      allLoadingAddons: all,
      allLoadingIds: new Set(all.map((a) => a.id)),
      visibleLoadingIds: visible,
    };
  }, [addons, filterCtx]);

  const [name, setName] = useState(() => initial?.name ?? '');
  const [note, setNote] = useState(() => initial?.description ?? '');
  const selection = useSelectionSet(() =>
    initial
      ? initial.enabledAddonIds
      : allLoadingAddons.filter((a) => a.enabled).map((a) => a.id),
  );
  const { selectedIds, setSelectedIds, toggleManyIds } = selection;

  const missingIds = useMemo(
    () => (initial?.enabledAddonIds ?? []).filter((id) => !allLoadingIds.has(id)),
    [initial, allLoadingIds],
  );

  const folderLoadingChips = useMemo(() => {
    if (!open || folders.length === 0) return [];
    const addonsById = new Map(addons.map((a) => [a.id, a]));
    const { cohesiveAddonFolder } = buildCohesiveFolderLookup(folders, bundles ?? [], addonsById);
    const flat = buildFlatFolderOptions(folders);
    return flat
      .map((opt) => {
        const descendants = collectDescendantFolderIds(opt.id, folders);
        const ids: string[] = [];
        for (const a of allLoadingAddons) {
          const fid = cohesiveAddonFolder.get(a.id);
          if (fid && descendants.has(fid) && visibleLoadingIds.has(a.id)) {
            ids.push(a.id);
          }
        }
        return { id: opt.id, label: opt.pathLabel, ids };
      })
      .filter((entry) => entry.ids.length > 0);
  }, [open, folders, bundles, addons, allLoadingAddons, visibleLoadingIds]);

  const canSubmit = !busy && Boolean(name.trim());
  const handleSave = () => {
    if (!canSubmit) return;
    void onSave({
      id: initial?.id ?? `prof-${crypto.randomUUID?.() ?? Date.now()}`,
      name: name.trim(),
      description: note.trim(),
      enabledAddonIds: Array.from(selectedIds),
    });
  };

  return (
    <Dialog
      open={open}
      wide
      title={initial ? t('common.edit') : t('organize.newProfile')}
      onClose={busy ? () => {} : onClose}
      actions={
        <DialogFooter
          confirmLabel={t('common.save')}
          cancelDisabled={busy}
          confirmDisabled={!canSubmit}
          onCancel={onClose}
          onConfirm={handleSave}
        />
      }
    >
      <div className="l4a-dialog-two-col">
        <TextField
          label={t('organize.profileName')}
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={submitOnEnter(canSubmit, handleSave)}
          autoFocus
        />
        <TextField
          label={t('organize.profileNote')}
          value={note}
          onChange={(e) => setNote(e.target.value)}
          onKeyDown={submitOnEnter(canSubmit, handleSave)}
        />
      </div>
      <div className="l4a-row-wrap" style={{ gap: 6 }}>
        <Button
          variant="tonal"
          size="sm"
          icon={<Sparkles size={14} />}
          onClick={() =>
            setSelectedIds(new Set(allLoadingAddons.filter((a) => a.enabled).map((a) => a.id)))
          }
        >
          {t('organize.captureEnabled')}
        </Button>
        {folderLoadingChips.map((chip) => {
          const allSelected = chip.ids.every((id) => selectedIds.has(id));
          return (
            <FilterChip
              key={chip.id}
              label={chip.label}
              count={chip.ids.length}
              selected={allSelected}
              onClick={() => toggleManyIds(chip.ids)}
            />
          );
        })}
      </div>
      <AddonPicker
        addons={allLoadingAddons}
        bundles={bundles}
        namePreference={namePreference}
        missingIds={missingIds}
        selection={selection}
      />
    </Dialog>
  );
}
