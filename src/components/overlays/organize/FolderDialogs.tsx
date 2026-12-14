import { useMemo, useState, type CSSProperties } from 'react';
import { useTranslation } from 'react-i18next';
import { FolderPlus, Inbox, Trash2 } from 'lucide-react';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  FolderDeletePolicy,
  FolderMode,
  SaveFolderRequest,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { resolveLibraryAddonCardFilter } from '../../../utils/contentFilter';
import { Button, Dialog, Select, TextField } from '../../m3/primitives';
import { FolderModeIcon } from '../../views/organize/OrganizeShared';
import {
  buildFlatFolderOptions,
  buildFolderTree,
  collectDescendantFolderIds,
  expandBundleAddonIds,
} from '../../views/organize/treeHelpers';
import { AddonPicker } from './AddonPicker';
import { ColorSwatchGrid, DialogFooter, OptionCardGroup } from './dialogPrimitives';
import {
  FOLDER_MODES,
  pickRandomFolderColor,
  submitOnEnter,
  useFolderLookupMaps,
  useSelectionSet,
} from './dialogHelpers';

export function FolderDialog({
  open,
  initial,
  defaultParentId,
  folders,
  preselectedAddonIds,
  addons,
  bundles,
  namePreference = 'workshop_title',
  busy,
  onClose,
  onSave,
}: {
  open: boolean;
  initial: AddonFolder | null;
  defaultParentId?: string | null;
  folders: AddonFolder[];
  preselectedAddonIds?: string[];
  addons: AddonSummary[];
  bundles?: BundleRecord[];
  namePreference?: AddonNamePreference;
  busy: boolean;
  onClose: () => void;
  onSave: (request: SaveFolderRequest, initialAddonIds?: string[]) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState(() => initial?.name ?? '');
  const [parentId, setParentId] = useState<string>(
    () => (initial ? (initial.parentId ?? '') : (defaultParentId ?? '')),
  );
  const [mode, setMode] = useState<FolderMode>(() => initial?.mode ?? 'normal');
  const [randomRootColor] = useState(() => pickRandomFolderColor(folders));
  const [colorTouched, setColorTouched] = useState(() => Boolean(initial));
  const [color, setColor] = useState(() => {
    if (initial) return initial.color ?? '';
    const inherited = defaultParentId
      ? folders.find((f) => f.id === defaultParentId)?.color
      : undefined;
    return inherited || randomRootColor;
  });
  const [note, setNote] = useState(() => initial?.note ?? '');
  const showMemberPicker = !initial && preselectedAddonIds !== undefined;
  const selection = useSelectionSet(() =>
    expandBundleAddonIds(preselectedAddonIds ?? [], bundles ?? []),
  );
  const { folderIdByAddonId, folderPathByFolderId } = useFolderLookupMaps(
    folders,
    bundles,
    addons,
    open && showMemberPicker,
  );

  const handleParentChange = (nextParentId: string) => {
    setParentId(nextParentId);
    if (!initial && !colorTouched) {
      const inherited = nextParentId
        ? folders.find((f) => f.id === nextParentId)?.color
        : undefined;
      setColor(inherited || randomRootColor);
    }
  };

  const excludedParents = useMemo(
    () => (open && initial ? collectDescendantFolderIds(initial.id, folders) : undefined),
    [open, initial, folders],
  );
  const parentOptions = useMemo(() => {
    if (!open) return [];
    const flat = buildFlatFolderOptions(folders, excludedParents);
    return [
      { value: '', label: t('organize.rootLevel') },
      ...flat.map((opt) => ({ value: opt.id, label: opt.label })),
    ];
  }, [open, folders, excludedParents, t]);

  const effectiveParentId = parentOptions.some((o) => o.value === parentId) ? parentId : '';
  const canSubmit = !busy && Boolean(name.trim());
  const handleSave = () => {
    if (!canSubmit) return;
    void onSave(
      {
        id: initial?.id ?? null,
        parentId: effectiveParentId || null,
        name: name.trim(),
        mode,
        color,
        note: note.trim(),
        sortOrder: initial?.sortOrder ?? null,
      },
      showMemberPicker ? Array.from(selection.selectedIds) : undefined,
    );
  };

  return (
    <Dialog
      open={open}
      wide={showMemberPicker}
      title={initial ? t('organize.editFolder') : t('organize.newFolder')}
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
          label={t('organize.folderName')}
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={submitOnEnter(canSubmit, handleSave)}
          autoFocus
        />
        <div className="md-field">
          <span className="md-field-label">{t('organize.parentFolder')}</span>
          <Select<string>
            ariaLabel={t('organize.parentFolder')}
            value={effectiveParentId}
            onChange={handleParentChange}
            options={parentOptions}
          />
        </div>
      </div>

      <div className="md-field">
        <span className="md-field-label">{t('organize.folderModeLabel')}</span>
        <OptionCardGroup
          value={mode}
          onChange={setMode}
          options={FOLDER_MODES.map((m) => ({
            value: m,
            label: t(`organize.folderModes.${m}`),
            description: t(`organize.folderModeDesc.${m}`),
            icon: <FolderModeIcon mode={m} size={15} />,
          }))}
        />
      </div>

      <div className="l4a-dialog-two-col">
        <div className="md-field">
          <span className="md-field-label">{t('organize.groupColor')}</span>
          <ColorSwatchGrid
            value={color}
            onChange={(hex) => {
              setColor(hex);
              setColorTouched(true);
            }}
          />
        </div>
        <TextField
          label={t('organize.profileNote')}
          value={note}
          onChange={(e) => setNote(e.target.value)}
          onKeyDown={submitOnEnter(canSubmit, handleSave)}
        />
      </div>

      {showMemberPicker && (
        <AddonPicker
          addons={addons}
          bundles={bundles}
          namePreference={namePreference}
          folderIdByAddonId={folderIdByAddonId}
          folderPathByFolderId={folderPathByFolderId}
          selection={selection}
        />
      )}
    </Dialog>
  );
}

export function ManageFolderMembersDialog({
  folder,
  folders,
  addons,
  bundles,
  namePreference = 'workshop_title',
  busy,
  onClose,
  onSave,
}: {
  folder: AddonFolder | null;
  folders: AddonFolder[];
  addons: AddonSummary[];
  bundles?: BundleRecord[];
  namePreference?: AddonNamePreference;
  busy: boolean;
  onClose: () => void;
  onSave: (folderId: string, addonIds: string[]) => Promise<void>;
}) {
  const { t } = useTranslation();
  const { folderIdByAddonId, folderPathByFolderId } = useFolderLookupMaps(
    folders,
    bundles,
    addons,
    Boolean(folder),
  );
  const initialIds = useMemo(() => {
    if (!folder) return [] as string[];
    const allInitial = new Set(folder.addonIds);
    for (const [aid, fid] of folderIdByAddonId.entries()) {
      if (fid === folder.id) allInitial.add(aid);
    }
    return Array.from(allInitial);
  }, [folder, folderIdByAddonId]);

  const selection = useSelectionSet(() => initialIds);

  if (!folder) return null;

  return (
    <Dialog
      open={Boolean(folder)}
      wide
      title={`${folder.name} · ${t('organize.addMembers')}`}
      onClose={busy ? () => {} : onClose}
      actions={
        <DialogFooter
          confirmLabel={t('common.save')}
          cancelDisabled={busy}
          confirmDisabled={busy}
          onCancel={onClose}
          onConfirm={() => void onSave(folder.id, Array.from(selection.selectedIds))}
        />
      }
    >
      <AddonPicker
        addons={addons}
        bundles={bundles}
        namePreference={namePreference}
        currentFolderId={folder.id}
        folderIdByAddonId={folderIdByAddonId}
        folderPathByFolderId={folderPathByFolderId}
        selection={selection}
      />
    </Dialog>
  );
}

export function MoveToFolderDialog({
  addonIds,
  folders,
  addons = [],
  bundles = [],
  busy,
  onClose,
  onMove,
  onCreateNewFolder,
}: {
  addonIds: string[];
  folders: AddonFolder[];
  addons?: AddonSummary[];
  bundles?: BundleRecord[];
  busy: boolean;
  onClose: () => void;
  onMove: (addonIds: string[], targetFolderId: string | null) => Promise<void>;
  onCreateNewFolder: (addonIds: string[]) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { options, visibleCountById, cohesiveAddonFolder } = useMemo(() => {
    if (addonIds.length === 0) {
      return {
        options: [],
        visibleCountById: new Map<string, number>(),
        cohesiveAddonFolder: new Map<string, string>(),
      };
    }
    const flat = buildFlatFolderOptions(folders);
    if (addons.length === 0) {
      const rawMap = new Map<string, string>();
      for (const f of folders) {
        for (const aid of f.addonIds) {
          if (!rawMap.has(aid)) rawMap.set(aid, f.id);
        }
      }
      return {
        options: flat,
        visibleCountById: new Map(folders.map((f) => [f.id, f.addonIds.length])),
        cohesiveAddonFolder: rawMap,
      };
    }
    const addonsById = new Map(addons.map((a) => [a.id, a]));
    const hiddenIds = new Set(
      addons.filter((a) => resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard).map((a) => a.id),
    );
    const tree = buildFolderTree(folders, addons, addonsById, bundles, false, hiddenIds);
    return {
      options: flat,
      visibleCountById: new Map(
        folders.map((f) => [f.id, tree.byId.get(f.id)?.directAddonIds.length ?? 0]),
      ),
      cohesiveAddonFolder: tree.cohesiveAddonFolder,
    };
  }, [addonIds.length, folders, addons, bundles, filterCtx]);

  if (addonIds.length === 0) return null;

  return (
    <Dialog
      open={addonIds.length > 0}
      title={t('organize.moveToFolder')}
      onClose={busy ? () => {} : onClose}
      actions={
        <>
          <Button
            variant="text"
            disabled={busy}
            icon={<FolderPlus size={14} />}
            onClick={() => onCreateNewFolder(addonIds)}
          >
            {t('organize.newFolder')}
          </Button>
          <Button variant="text" disabled={busy} onClick={onClose}>
            {t('common.close')}
          </Button>
        </>
      }
    >
      <div className="l4a-picker-list">
        <button
          type="button"
          disabled={busy}
          className="l4a-picker-row"
          onClick={() => void onMove(addonIds, null)}
        >
          <Inbox
            size={15}
            style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
          />
          <span className="md-body-medium l4a-truncate" style={{ flex: 1 }}>
            {t('organize.moveToUnorganized')}
          </span>
        </button>

        {options.length === 0 ? (
          <div
            style={{
              padding: 20,
              textAlign: 'center',
              color: 'var(--md-sys-color-on-surface-variant)',
            }}
          >
            {t('organize.noFoldersHint')}
          </div>
        ) : (
          options.map((opt) => {
            const allIn = addonIds.every((id) => cohesiveAddonFolder.get(id) === opt.id);
            return (
              <button
                key={opt.id}
                type="button"
                disabled={busy}
                className="l4a-picker-row"
                style={{ paddingLeft: 12 + opt.depth * 18 }}
                onClick={() => void onMove(addonIds, opt.id)}
              >
                <span
                  className="l4a-tree-folder-glyph"
                  style={{ '--folder-accent': opt.folder.color || undefined } as CSSProperties}
                  aria-hidden="true"
                >
                  <FolderModeIcon mode={opt.folder.mode} size={14} />
                </span>
                <span className="md-body-medium l4a-truncate" style={{ flex: 1 }}>
                  {opt.folder.name}
                </span>
                <span className="md-pill" data-tone={allIn ? 'primary' : 'surface'}>
                  {visibleCountById.get(opt.id) ?? 0}
                </span>
              </button>
            );
          })
        )}
      </div>
    </Dialog>
  );
}

export function DeleteFolderDialog({
  folder,
  hasSubfolders,
  hasAddons,
  busy,
  onClose,
  onConfirm,
}: {
  folder: AddonFolder | null;
  hasSubfolders: boolean;
  hasAddons: boolean;
  busy: boolean;
  onClose: () => void;
  onConfirm: (folderId: string, policy: FolderDeletePolicy) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [policy, setPolicy] = useState<FolderDeletePolicy>('promote_children');

  if (!folder) return null;
  const showPolicyOptions = hasSubfolders || (hasAddons && Boolean(folder.parentId));

  return (
    <Dialog
      open={Boolean(folder)}
      title={t('organize.deleteFolderTitle', { name: folder.name })}
      icon={<Trash2 size={20} style={{ color: 'var(--md-sys-color-error)' }} />}
      onClose={busy ? () => {} : onClose}
      actions={
        <DialogFooter
          confirmLabel={t('common.delete')}
          confirmTone="error"
          cancelDisabled={busy}
          confirmDisabled={busy}
          onCancel={onClose}
          onConfirm={() => void onConfirm(folder.id, policy)}
        />
      }
    >
      <p
        className="md-body-medium"
        style={{ margin: 0, color: 'var(--md-sys-color-on-surface-variant)' }}
      >
        {t('organize.deleteFolderSafeHint')}
      </p>

      {showPolicyOptions && (
        <OptionCardGroup
          singleColumn
          value={policy}
          onChange={setPolicy}
          options={[
            {
              value: 'promote_children',
              label: t('organize.deletePolicyPromote'),
              description: t('organize.deletePolicyPromoteDesc'),
            },
            {
              value: 'ungroup_subtree',
              label: t('organize.deletePolicyUngroup'),
              description: t('organize.deletePolicyUngroupDesc'),
            },
          ]}
        />
      )}
    </Dialog>
  );
}
