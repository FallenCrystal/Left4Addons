import { useMemo, useState, type CSSProperties } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Check,
  ExternalLink,
  FolderPlus,
  Inbox,
  Layers,
  Search,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  FolderDeletePolicy,
  FolderMode,
  LoadoutProfile,
  SaveFolderRequest,
} from '../../api/ipc';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import {
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  getAddonSearchRedaction,
  getFilteredAddonFallbackCover,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
} from '../../utils/contentFilter';
import {
  extractWorkshopIdInput,
  formatBytes,
  matchesAddonSearch,
} from '../../utils/format';
import { AddonCover } from '../m3/AddonCover';
import { FilterFailureBadge } from '../m3/ContentFilterIndicators';
import {
  Button,
  Checkbox,
  Dialog,
  FilterChip,
  IconButton,
  Select,
  Switch,
  TextField,
} from '../m3/primitives';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
  summarizeBundle,
} from '../views/library/helpers';
import { FolderModeIcon } from '../views/organize/OrganizeShared';
import {
  buildFlatFolderOptions,
  collectDescendantFolderIds,
  resolveBundleFolderId,
} from '../views/organize/treeHelpers';

const FOLDER_COLORS = ['#246A4D', '#006399', '#964422', '#6750A4', '#8B5E00', '#AD2E56', '#3D6373'];
const FOLDER_MODES: FolderMode[] = ['normal', 'single', 'single_random', 'lockstep'];

function pickRandomFolderColor(existingFolders: readonly AddonFolder[]): string {
  const usage = new Map<string, number>();
  for (const hex of FOLDER_COLORS) usage.set(hex, 0);
  for (const f of existingFolders) {
    if (!f.parentId && f.color && usage.has(f.color)) {
      usage.set(f.color, (usage.get(f.color) ?? 0) + 1);
    }
  }
  const minCount = Math.min(...usage.values());
  const candidates = FOLDER_COLORS.filter((hex) => (usage.get(hex) ?? 0) === minCount);
  const pool = candidates.length > 0 ? candidates : FOLDER_COLORS;
  return pool[Math.floor(Math.random() * pool.length)];
}

function useSelectionSet(init: () => Iterable<string>) {
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set(init()));
  const toggleId = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };
  const toggleManyIds = (ids: string[]) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      const allSelected = ids.every((id) => next.has(id));
      for (const id of ids) {
        if (allSelected) next.delete(id);
        else next.add(id);
      }
      return next;
    });
  };
  const selectMany = (ids: string[]) => setSelectedIds((prev) => new Set([...prev, ...ids]));
  const clearAll = () => setSelectedIds(new Set());
  return { selectedIds, setSelectedIds, toggleId, toggleManyIds, selectMany, clearAll };
}

function useFolderLookupMaps(folders: readonly AddonFolder[], active: boolean) {
  return useMemo(() => {
    if (!active) {
      return {
        folderIdByAddonId: new Map<string, string>(),
        folderPathByFolderId: new Map<string, string>(),
      };
    }
    const flat = buildFlatFolderOptions(folders);
    const folderPathByFolderId = new Map(flat.map((o) => [o.id, o.pathLabel]));
    const folderIdByAddonId = new Map<string, string>();
    for (const f of folders) {
      for (const aid of f.addonIds) {
        if (!folderIdByAddonId.has(aid)) folderIdByAddonId.set(aid, f.id);
      }
    }
    return { folderIdByAddonId, folderPathByFolderId };
  }, [folders, active]);
}

type PickerFilterMode = 'all' | 'unorganized' | 'selected' | 'manual';

type PickerEntry =
  | {
      kind: 'addon';
      key: string;
      addonIds: string[];
      addon: AddonSummary;
      folderId: string | null;
      folderPath?: string;
    }
  | {
      kind: 'bundle';
      key: string;
      addonIds: string[];
      bundle: BundleRecord;
      members: AddonSummary[];
      folderId: string | null;
      folderPath?: string;
    };

function AddonPicker({
  addons,
  bundles,
  namePreference = 'workshop_title',
  missingIds,
  currentFolderId,
  folderIdByAddonId,
  folderPathByFolderId,
  selected,
  onToggle,
  onToggleMany,
  onSelectMany,
  onClearAll,
}: {
  addons: AddonSummary[];
  bundles?: BundleRecord[];
  namePreference?: AddonNamePreference;
  missingIds?: string[];
  currentFolderId?: string;
  folderIdByAddonId?: ReadonlyMap<string, string>;
  folderPathByFolderId?: ReadonlyMap<string, string>;
  selected: Set<string>;
  onToggle: (id: string) => void;
  onToggleMany?: (ids: string[]) => void;
  onSelectMany?: (ids: string[]) => void;
  onClearAll?: () => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const [filter, setFilter] = useState('');
  const [mode, setMode] = useState<PickerFilterMode>('all');

  const nonHiddenAddons = useMemo(
    () => addons.filter((a) => !resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard),
    [addons, filterCtx],
  );

  const entries = useMemo<PickerEntry[]>(() => {
    const addonsById = new Map(nonHiddenAddons.map((a) => [a.id, a]));
    const claimed = new Set<string>();
    const out: PickerEntry[] = [];

    if (bundles && bundles.length > 0) {
      for (const bundle of bundles) {
        const installed = getInstalledBundleMembers(bundle, addonsById).filter(
          (a) => !claimed.has(a.id),
        );
        if (!canCollapseCampaignBundle(installed)) continue;
        for (const m of installed) claimed.add(m.id);
        const resolvedFid = folderIdByAddonId
          ? resolveBundleFolderId(bundle, addonsById, folderIdByAddonId)
          : null;
        out.push({
          kind: 'bundle',
          key: `bundle:${bundle.id}`,
          addonIds: installed.map((m) => m.id),
          bundle,
          members: installed,
          folderId: resolvedFid,
          folderPath: resolvedFid ? folderPathByFolderId?.get(resolvedFid) : undefined,
        });
      }
    }

    for (const addon of nonHiddenAddons) {
      if (claimed.has(addon.id)) continue;
      const fid = folderIdByAddonId?.get(addon.id) ?? null;
      out.push({
        kind: 'addon',
        key: addon.id,
        addonIds: [addon.id],
        addon,
        folderId: fid,
        folderPath: fid ? folderPathByFolderId?.get(fid) : undefined,
      });
    }

    if (currentFolderId) {
      const priority = (entry: PickerEntry): number => {
        if (entry.folderId === currentFolderId) return 0;
        if (!entry.folderId) return 1;
        return 2;
      };
      out.sort((a, b) => priority(a) - priority(b));
    }

    return out;
  }, [nonHiddenAddons, bundles, folderIdByAddonId, folderPathByFolderId, currentFolderId]);

  const unorganizedCount = useMemo(
    () => entries.filter((e) => !e.folderId).length,
    [entries],
  );

  const selectedFilterSet = mode === 'selected' ? selected : null;
  const visible = useMemo(() => {
    const q = filter.trim();
    const qLower = q.toLowerCase();
    return entries.filter((entry) => {
      if (selectedFilterSet && !entry.addonIds.every((id) => selectedFilterSet.has(id))) {
        return false;
      }
      if (mode === 'unorganized' && entry.folderId !== null) return false;
      if (mode === 'manual') {
        const hasLoading =
          entry.kind === 'bundle'
            ? entry.members.some((m) => m.primaryDir === 'loading')
            : entry.addon.primaryDir === 'loading';
        if (!hasLoading) return false;
      }
      if (!q) return true;
      if (entry.kind === 'bundle') {
        const coverPres = resolveBundleCoverPresentation(entry.members, filterCtx, {
          allMembers: entry.members,
          bundleCoverImage: entry.bundle.coverImage,
          bundleName: entry.bundle.name,
        });
        if (
          !coverPres.redactTitle &&
          !coverPres.blurWholeCard &&
          entry.bundle.name.toLowerCase().includes(qLower)
        ) {
          return true;
        }
        return entry.members.some((m) =>
          matchesAddonSearch(m, q, getAddonSearchRedaction(m, filterCtx)),
        );
      }
      return matchesAddonSearch(entry.addon, q, getAddonSearchRedaction(entry.addon, filterCtx));
    });
  }, [entries, filter, mode, selectedFilterSet, filterCtx]);

  const hasMixedDirs = useMemo(
    () =>
      nonHiddenAddons.some((a) => a.primaryDir === 'loading') &&
      nonHiddenAddons.some((a) => a.primaryDir === 'workshop'),
    [nonHiddenAddons],
  );

  const handleToggleEntry = (ids: string[]) => {
    if (ids.length === 1) {
      onToggle(ids[0]);
    } else if (onToggleMany) {
      onToggleMany(ids);
    } else {
      for (const id of ids) onToggle(id);
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <span className="md-field-label">{t('organize.pickAddons')}</span>
        <div className="l4a-row-wrap" style={{ gap: 4 }}>
          {onSelectMany && visible.length > 0 && (
            <Button
              variant="text"
              size="sm"
              onClick={() => onSelectMany(visible.flatMap((entry) => entry.addonIds))}
            >
              {t('organize.pickerSelectVisible')}
            </Button>
          )}
          {onClearAll && selected.size > 0 && (
            <Button variant="text" size="sm" onClick={onClearAll}>
              {t('organize.pickerClear')}
            </Button>
          )}
        </div>
      </div>

      <div className="md-search-bar" style={{ height: 40, minWidth: 0 }}>
        <Search
          size={16}
          style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
        />
        <input
          className="md-search-input"
          style={{ fontSize: 13 }}
          placeholder={t('library.searchPlaceholder')}
          aria-label={t('common.search')}
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
        {filter && (
          <IconButton size="sm" label={t('common.clear')} onClick={() => setFilter('')}>
            <X size={14} />
          </IconButton>
        )}
      </div>

      <div className="md-chip-row">
        <FilterChip
          label={t('organize.pickerAll')}
          count={entries.length}
          selected={mode === 'all'}
          onClick={() => setMode('all')}
        />
        {folderIdByAddonId && (
          <FilterChip
            label={t('organize.pickerUnorganized')}
            count={unorganizedCount}
            selected={mode === 'unorganized'}
            onClick={() => setMode((m) => (m === 'unorganized' ? 'all' : 'unorganized'))}
          />
        )}
        <FilterChip
          label={t('organize.pickerSelected', { count: selected.size })}
          selected={mode === 'selected'}
          onClick={() => setMode((m) => (m === 'selected' ? 'all' : 'selected'))}
        />
        {hasMixedDirs && (
          <FilterChip
            label={t('organize.pickerManual')}
            selected={mode === 'manual'}
            onClick={() => setMode((m) => (m === 'manual' ? 'all' : 'manual'))}
          />
        )}
      </div>

      <div className="l4a-picker-list l4a-picker-list-tall">
        {missingIds?.map((id) => {
          const checked = selected.has(id);
          return (
            <div key={id} className="l4a-picker-row" onClick={() => onToggle(id)}>
              <Checkbox checked={checked} label={id} onChange={() => onToggle(id)} />
              <span className="md-body-medium md-mono l4a-truncate" style={{ flex: 1 }}>
                {id}
              </span>
              <span className="md-pill" data-tone="error">
                {t('organize.missingInProfile')}
              </span>
            </div>
          );
        })}
        {visible.length === 0 ? (
          <div
            style={{
              padding: 24,
              textAlign: 'center',
              color: 'var(--md-sys-color-on-surface-variant)',
            }}
          >
            {t('common.noResults')}
          </div>
        ) : (
          visible.map((entry) => {
            if (entry.kind === 'bundle') {
              const checked = entry.addonIds.every((id) => selected.has(id));
              const summary = summarizeBundle(entry.members);
              const coverPres = resolveBundleCoverPresentation(entry.members, filterCtx, {
                allMembers: entry.members,
                bundleCoverImage: entry.bundle.coverImage,
                bundleName: entry.bundle.name,
              });
              const displayName =
                coverPres.redactTitle || coverPres.blurWholeCard
                  ? formatRedactedAddonLabel(
                      summary.firstWorkshopId,
                      t,
                      coverPres.failureDisplay,
                    )
                  : entry.bundle.name;
              const authorText = coverPres.redactAuthor
                ? t('filter.redactedAuthor')
                : coverPres.author || t('common.unknown');
              const isInOtherFolder = Boolean(
                entry.folderId && entry.folderId !== currentFolderId && entry.folderPath,
              );

              return (
                <div
                  key={entry.key}
                  className="l4a-picker-row"
                  data-selected={checked ? 'true' : 'false'}
                  onClick={() => handleToggleEntry(entry.addonIds)}
                >
                  <Checkbox
                    checked={checked}
                    label={displayName}
                    onChange={() => handleToggleEntry(entry.addonIds)}
                  />
                  <div className="l4a-picker-thumb">
                    <AddonCover
                      compact
                      src={coverPres.src}
                      fallbackSrc={coverPres.fallbackSrc}
                      title={displayName}
                      category="Campaign"
                      filterMode={coverPres.coverMode}
                      evaluation={coverPres.coverEvaluation}
                    />
                  </div>
                  <div className="l4a-list-main">
                    <div className="l4a-row-wrap" style={{ gap: 6 }}>
                      <span className="md-pill" data-tone="secondary">
                        <Layers size={11} />
                        {t('library.bundleParts', { count: entry.members.length })}
                      </span>
                      <span className="md-title-small l4a-truncate">{displayName}</span>
                    </div>
                    <div className="l4a-addon-meta">
                      <span className="l4a-truncate">{authorText}</span>
                      <span>·</span>
                      <span>{formatBytes(summary.totalSize)}</span>
                      <FilterFailureBadge state={coverPres} />
                    </div>
                  </div>
                  <div className="l4a-row-wrap" style={{ gap: 6, flexShrink: 0 }}>
                    {isInOtherFolder && (
                      <span className="md-pill" data-tone="tertiary">
                        {t('organize.pickerInOtherFolder', { folder: entry.folderPath })}
                      </span>
                    )}
                    {summary.primaryDir && (
                      <span className="md-pill" data-tone="surface">
                        {summary.primaryDir === 'loading'
                          ? t('library.loadingDir')
                          : t('library.workshopDir')}
                      </span>
                    )}
                  </div>
                </div>
              );
            }

            const { addon } = entry;
            const checked = selected.has(addon.id);
            const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx);
            const searchRedaction = getAddonSearchRedaction(addon, filterCtx);
            const displayName = formatFilteredAddonTitle(addon, namePreference, filterCtx, t);
            const authorText =
              searchRedaction.redactMeta || cardFilter.blurWholeCard
                ? t('filter.redactedAuthor')
                : addon.author || t('common.unknown');
            const { pendingEvaluation, failureDisplay, coverMode } = cardFilter;
            const evaluation = { pendingEvaluation, failureDisplay, coverMode };
            const isInOtherFolder = Boolean(
              entry.folderId && entry.folderId !== currentFolderId && entry.folderPath,
            );
            return (
              <div
                key={addon.id}
                className="l4a-picker-row"
                data-selected={checked ? 'true' : 'false'}
                onClick={() => onToggle(addon.id)}
              >
                <Checkbox
                  checked={checked}
                  label={displayName}
                  onChange={() => onToggle(addon.id)}
                />
                <div className="l4a-picker-thumb">
                  <AddonCover
                    compact
                    src={addon.coverImage}
                    fallbackSrc={getFilteredAddonFallbackCover(addon, filterCtx)}
                    title={displayName}
                    category={addon.categories[0]}
                    filterMode={coverMode}
                    evaluation={evaluation}
                  />
                </div>
                <div className="l4a-list-main">
                  <span className="md-title-small l4a-truncate">{displayName}</span>
                  <div className="l4a-addon-meta">
                    <span className="l4a-truncate">{authorText}</span>
                    <span>·</span>
                    <span>{formatBytes(addon.fileSize)}</span>
                    <FilterFailureBadge state={evaluation} />
                  </div>
                </div>
                <div className="l4a-row-wrap" style={{ gap: 6, flexShrink: 0 }}>
                  {isInOtherFolder && (
                    <span className="md-pill" data-tone="tertiary">
                      {t('organize.pickerInOtherFolder', { folder: entry.folderPath })}
                    </span>
                  )}
                  {addon.installState !== 'installed' ? (
                    <span className="md-pill" data-tone="surface">
                      {addon.installState === 'missing_file'
                        ? t('library.missingFile')
                        : t('library.uninstalledKnown')}
                    </span>
                  ) : (
                    addon.primaryDir && (
                      <span className="md-pill" data-tone="surface">
                        {addon.primaryDir === 'loading'
                          ? t('library.loadingDir')
                          : t('library.workshopDir')}
                      </span>
                    )
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}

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
  const { selectedIds, toggleId, toggleManyIds, selectMany, clearAll } = useSelectionSet(
    () => preselectedAddonIds ?? [],
  );
  const { folderIdByAddonId, folderPathByFolderId } = useFolderLookupMaps(
    folders,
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

  return (
    <Dialog
      open={open}
      wide={showMemberPicker}
      title={initial ? t('organize.editFolder') : t('organize.newFolder')}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            disabled={busy || !name.trim()}
            onClick={() =>
              void onSave(
                {
                  id: initial?.id ?? null,
                  parentId: parentId || null,
                  name: name.trim(),
                  mode,
                  color,
                  note: note.trim(),
                  sortOrder: initial?.sortOrder ?? null,
                },
                showMemberPicker ? Array.from(selectedIds) : undefined,
              )
            }
          >
            {t('common.save')}
          </Button>
        </>
      }
    >
      <div className="l4a-dialog-two-col">
        <TextField
          label={t('organize.folderName')}
          value={name}
          onChange={(e) => setName(e.target.value)}
          autoFocus
        />
        <div className="md-field">
          <span className="md-field-label">{t('organize.parentFolder')}</span>
          <Select<string>
            ariaLabel={t('organize.parentFolder')}
            value={parentId}
            onChange={handleParentChange}
            options={parentOptions}
          />
        </div>
      </div>

      <div className="md-field">
        <span className="md-field-label">{t('organize.folderModeLabel')}</span>
        <div className="l4a-mode-grid">
          {FOLDER_MODES.map((m) => {
            const active = mode === m;
            return (
              <button
                key={m}
                type="button"
                className="l4a-mode-option"
                data-selected={active ? 'true' : 'false'}
                onClick={() => setMode(m)}
              >
                <div className="l4a-row-wrap" style={{ gap: 6 }}>
                  <FolderModeIcon mode={m} size={15} />
                  <span className="md-label-large">{t(`organize.folderModes.${m}`)}</span>
                </div>
                <span className="md-body-small l4a-mode-desc">
                  {t(`organize.folderModeDesc.${m}`)}
                </span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="l4a-dialog-two-col">
        <div className="md-field">
          <span className="md-field-label">{t('organize.groupColor')}</span>
          <div className="l4a-color-swatches">
            {(color && !FOLDER_COLORS.some((c) => c.toLowerCase() === color.toLowerCase())
              ? [color, ...FOLDER_COLORS]
              : FOLDER_COLORS
            ).map((hex) => {
              const selected = color.toLowerCase() === hex.toLowerCase();
              return (
                <button
                  key={hex}
                  type="button"
                  className="l4a-swatch"
                  style={{ backgroundColor: hex }}
                  data-selected={selected ? 'true' : 'false'}
                  aria-label={hex}
                  onClick={() => {
                    setColor(hex);
                    setColorTouched(true);
                  }}
                >
                  {selected && <Check size={15} strokeWidth={2.8} />}
                </button>
              );
            })}
          </div>
        </div>
        <TextField
          label={t('organize.profileNote')}
          value={note}
          onChange={(e) => setNote(e.target.value)}
        />
      </div>

      {showMemberPicker && (
        <AddonPicker
          addons={addons}
          bundles={bundles}
          namePreference={namePreference}
          folderIdByAddonId={folderIdByAddonId}
          folderPathByFolderId={folderPathByFolderId}
          selected={selectedIds}
          onToggle={toggleId}
          onToggleMany={toggleManyIds}
          onSelectMany={selectMany}
          onClearAll={clearAll}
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
  const filterCtx = useContentFilterContext();
  const { folderIdByAddonId, folderPathByFolderId } = useFolderLookupMaps(
    folders,
    Boolean(folder),
  );
  const { hiddenMemberIds, initialVisibleIds } = useMemo(() => {
    if (!folder) return { hiddenMemberIds: [] as string[], initialVisibleIds: [] as string[] };
    const allInitial = new Set(folder.addonIds);
    const addonsById = new Map(addons.map((a) => [a.id, a]));
    if (bundles && bundles.length > 0) {
      for (const b of bundles) {
        const installed = getInstalledBundleMembers(b, addonsById);
        if (!canCollapseCampaignBundle(installed)) continue;
        if (resolveBundleFolderId(b, addonsById, folderIdByAddonId) === folder.id) {
          for (const m of installed) allInitial.add(m.id);
        }
      }
    }
    const hidden: string[] = [];
    const visible: string[] = [];
    for (const id of allInitial) {
      const addon = addonsById.get(id);
      if (addon && resolveLibraryAddonCardFilter(addon, filterCtx).hiddenCard) {
        hidden.push(id);
      } else {
        visible.push(id);
      }
    }
    return { hiddenMemberIds: hidden, initialVisibleIds: visible };
  }, [folder, addons, bundles, folderIdByAddonId, filterCtx]);

  const { selectedIds, toggleId, toggleManyIds, selectMany, clearAll } = useSelectionSet(
    () => initialVisibleIds,
  );

  if (!folder) return null;

  return (
    <Dialog
      open={Boolean(folder)}
      wide
      title={`${folder.name} · ${t('organize.addMembers')}`}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            disabled={busy}
            onClick={() =>
              void onSave(folder.id, Array.from(new Set([...hiddenMemberIds, ...selectedIds])))
            }
          >
            {t('common.save')}
          </Button>
        </>
      }
    >
      <AddonPicker
        addons={addons}
        bundles={bundles}
        namePreference={namePreference}
        currentFolderId={folder.id}
        folderIdByAddonId={folderIdByAddonId}
        folderPathByFolderId={folderPathByFolderId}
        selected={selectedIds}
        onToggle={toggleId}
        onToggleMany={toggleManyIds}
        onSelectMany={selectMany}
        onClearAll={clearAll}
      />
    </Dialog>
  );
}

export function MoveToFolderDialog({
  addonIds,
  folders,
  busy,
  onClose,
  onMove,
  onCreateNewFolder,
}: {
  addonIds: string[];
  folders: AddonFolder[];
  busy: boolean;
  onClose: () => void;
  onMove: (addonIds: string[], targetFolderId: string | null) => Promise<void>;
  onCreateNewFolder: (addonIds: string[]) => void;
}) {
  const { t } = useTranslation();
  const options = useMemo(
    () => (addonIds.length > 0 ? buildFlatFolderOptions(folders) : []),
    [addonIds.length, folders],
  );

  if (addonIds.length === 0) return null;

  return (
    <Dialog
      open={addonIds.length > 0}
      title={t('organize.moveToFolder')}
      onClose={onClose}
      actions={
        <>
          <Button
            variant="text"
            icon={<FolderPlus size={14} />}
            onClick={() => onCreateNewFolder(addonIds)}
          >
            {t('organize.newFolder')}
          </Button>
          <Button variant="text" onClick={onClose}>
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
          <Inbox size={15} style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }} />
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
            const allIn = addonIds.every((id) => opt.folder.addonIds.includes(id));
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
                  {opt.folder.addonIds.length}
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

  return (
    <Dialog
      open={Boolean(folder)}
      title={t('organize.deleteFolderTitle', { name: folder.name })}
      icon={<Trash2 size={20} style={{ color: 'var(--md-sys-color-error)' }} />}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            tone="error"
            disabled={busy}
            onClick={() => void onConfirm(folder.id, policy)}
          >
            {t('common.delete')}
          </Button>
        </>
      }
    >
      <p className="md-body-medium" style={{ margin: 0, color: 'var(--md-sys-color-on-surface-variant)' }}>
        {t('organize.deleteFolderSafeHint')}
      </p>

      {(hasSubfolders || hasAddons) && (
        <div className="l4a-mode-grid" style={{ gridTemplateColumns: '1fr' }}>
          <button
            type="button"
            className="l4a-mode-option"
            data-selected={policy === 'promote_children' ? 'true' : 'false'}
            onClick={() => setPolicy('promote_children')}
          >
            <span className="md-label-large">{t('organize.deletePolicyPromote')}</span>
            <span className="md-body-small l4a-mode-desc">
              {t('organize.deletePolicyPromoteDesc')}
            </span>
          </button>
          <button
            type="button"
            className="l4a-mode-option"
            data-selected={policy === 'ungroup_subtree' ? 'true' : 'false'}
            onClick={() => setPolicy('ungroup_subtree')}
          >
            <span className="md-label-large">{t('organize.deletePolicyUngroup')}</span>
            <span className="md-body-small l4a-mode-desc">
              {t('organize.deletePolicyUngroupDesc')}
            </span>
          </button>
        </div>
      )}
    </Dialog>
  );
}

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
  const { selectedIds, toggleId, selectMany, clearAll } = useSelectionSet(
    () => preselectedIds ?? [],
  );

  return (
    <Dialog
      open={open}
      wide
      title={t('organize.newBundle')}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            disabled={busy || !name.trim() || selectedIds.size === 0}
            onClick={() => void onCreate(name.trim(), Array.from(selectedIds))}
          >
            {t('common.create')}
          </Button>
        </>
      }
    >
      <TextField
        label={t('organize.bundleName')}
        value={name}
        onChange={(e) => setName(e.target.value)}
        autoFocus
      />
      <AddonPicker
        addons={addons}
        namePreference={namePreference}
        selected={selectedIds}
        onToggle={toggleId}
        onSelectMany={selectMany}
        onClearAll={clearAll}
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

  return (
    <Dialog
      open={open}
      title={t('organize.newCollection')}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            disabled={busy || !parsedId}
            onClick={() => parsedId && void onTrack(parsedId, autoSync)}
          >
            {t('common.confirm')}
          </Button>
        </>
      }
    >
      <TextField
        label={t('organize.collectionInput')}
        value={raw}
        onChange={(e) => setRaw(e.target.value)}
        autoFocus
      />
      <div className="l4a-setting-row">
        <span className="md-body-medium">{t('organize.autoSync')}</span>
        <Switch checked={autoSync} label={t('organize.autoSync')} onChange={setAutoSync} />
      </div>
    </Dialog>
  );
}

export function ProfileDialog({
  open,
  initial,
  addons,
  folders = [],
  namePreference = 'workshop_title',
  busy,
  onClose,
  onSave,
}: {
  open: boolean;
  initial: LoadoutProfile | null;
  addons: AddonSummary[];
  folders?: AddonFolder[];
  namePreference?: AddonNamePreference;
  busy: boolean;
  onClose: () => void;
  onSave: (profile: LoadoutProfile) => Promise<void>;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const {
    allLoadingAddons,
    allLoadingIds,
    visibleLoadingAddons,
    visibleLoadingIds,
    hiddenLoadingIds,
  } = useMemo(() => {
    const all = addons.filter((a) => a.installState === 'installed' && a.primaryDir === 'loading');
    const visible: AddonSummary[] = [];
    const hidden = new Set<string>();
    for (const a of all) {
      if (resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard) hidden.add(a.id);
      else visible.push(a);
    }
    return {
      allLoadingAddons: all,
      allLoadingIds: new Set(all.map((a) => a.id)),
      visibleLoadingAddons: visible,
      visibleLoadingIds: new Set(visible.map((a) => a.id)),
      hiddenLoadingIds: hidden,
    };
  }, [addons, filterCtx]);

  const [name, setName] = useState(() => initial?.name ?? '');
  const [note, setNote] = useState(() => initial?.description ?? '');
  const [preservedHiddenIds, setPreservedHiddenIds] = useState<string[]>(() =>
    initial
      ? initial.enabledAddonIds.filter((id) => hiddenLoadingIds.has(id))
      : allLoadingAddons.filter((a) => a.enabled && hiddenLoadingIds.has(a.id)).map((a) => a.id),
  );
  const { selectedIds, setSelectedIds, toggleId, toggleManyIds, selectMany, clearAll } =
    useSelectionSet(() =>
      initial
        ? initial.enabledAddonIds.filter((id) => !hiddenLoadingIds.has(id))
        : visibleLoadingAddons.filter((a) => a.enabled).map((a) => a.id),
    );

  const missingIds = useMemo(
    () => (initial?.enabledAddonIds ?? []).filter((id) => !allLoadingIds.has(id)),
    [initial, allLoadingIds],
  );

  const folderLoadingChips = useMemo(() => {
    if (!open) return [];
    const flat = buildFlatFolderOptions(folders);
    return flat
      .map((opt) => {
        const descendants = collectDescendantFolderIds(opt.id, folders);
        const ids: string[] = [];
        const seen = new Set<string>();
        for (const f of folders) {
          if (!descendants.has(f.id)) continue;
          for (const aid of f.addonIds) {
            if (visibleLoadingIds.has(aid) && !seen.has(aid)) {
              seen.add(aid);
              ids.push(aid);
            }
          }
        }
        return { id: opt.id, label: opt.pathLabel, ids };
      })
      .filter((entry) => entry.ids.length > 0);
  }, [open, folders, visibleLoadingIds]);

  return (
    <Dialog
      open={open}
      wide
      title={initial ? t('common.edit') : t('organize.newProfile')}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            disabled={busy || !name.trim()}
            onClick={() =>
              void onSave({
                id: initial?.id ?? `prof-${crypto.randomUUID?.() ?? Date.now()}`,
                name: name.trim(),
                description: note.trim(),
                enabledAddonIds: Array.from(new Set([...preservedHiddenIds, ...selectedIds])),
              })
            }
          >
            {t('common.save')}
          </Button>
        </>
      }
    >
      <div className="l4a-dialog-two-col">
        <TextField
          label={t('organize.profileName')}
          value={name}
          onChange={(e) => setName(e.target.value)}
          autoFocus
        />
        <TextField
          label={t('organize.profileNote')}
          value={note}
          onChange={(e) => setNote(e.target.value)}
        />
      </div>
      <div className="l4a-row-wrap" style={{ gap: 6 }}>
        <Button
          variant="tonal"
          size="sm"
          icon={<Sparkles size={14} />}
          onClick={() => {
            setSelectedIds(new Set(visibleLoadingAddons.filter((a) => a.enabled).map((a) => a.id)));
            setPreservedHiddenIds(
              allLoadingAddons
                .filter((a) => a.enabled && hiddenLoadingIds.has(a.id))
                .map((a) => a.id),
            );
          }}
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
        addons={visibleLoadingAddons}
        namePreference={namePreference}
        missingIds={missingIds}
        selected={selectedIds}
        onToggle={toggleId}
        onSelectMany={selectMany}
        onClearAll={clearAll}
      />
    </Dialog>
  );
}

export function WorkshopToggleDialog({
  target,
  namePreference = 'workshop_title',
  busy,
  onClose,
  onMoveThenToggle,
  onToggleDirectly,
}: {
  target: { addon: AddonSummary; enabled: boolean } | null;
  namePreference?: AddonNamePreference;
  busy: boolean;
  onClose: () => void;
  onMoveThenToggle: (addon: AddonSummary, enabled: boolean) => Promise<void>;
  onToggleDirectly: (addon: AddonSummary, enabled: boolean) => Promise<void>;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  if (!target) return null;

  const redaction = getAddonSearchRedaction(target.addon, filterCtx);
  const targetLabel =
    redaction.redactTitle || redaction.redactMeta
      ? formatRedactedAddonLabel(target.addon.workshopId, t)
      : target.addon.currentFileName ||
        formatFilteredAddonTitle(target.addon, namePreference, filterCtx, t);

  return (
    <Dialog
      open={Boolean(target)}
      title={t('dialogs.workshopToggleTitle')}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="outlined"
            disabled={busy}
            onClick={() => void onToggleDirectly(target.addon, target.enabled)}
          >
            {t('dialogs.toggleDirectly')}
          </Button>
          <Button
            variant="filled"
            disabled={busy}
            onClick={() => void onMoveThenToggle(target.addon, target.enabled)}
          >
            {t('dialogs.moveFirst')}
          </Button>
        </>
      }
    >
      <div className="l4a-path-chip">
        <span className="md-mono l4a-truncate">{targetLabel}</span>
      </div>
    </Dialog>
  );
}

export function ExternalLinkDialog({
  url,
  onOpen,
  onClose,
}: {
  url: string | null;
  onOpen: (url: string) => Promise<boolean>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [opening, setOpening] = useState(false);

  if (!url) return null;

  return (
    <Dialog
      open={Boolean(url)}
      title={t('dialogs.externalLinkTitle')}
      icon={<ExternalLink size={20} style={{ color: 'var(--md-sys-color-primary)' }} />}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            disabled={opening}
            onClick={async () => {
              setOpening(true);
              try {
                const ok = await onOpen(url);
                if (ok) onClose();
              } finally {
                setOpening(false);
              }
            }}
          >
            {t('common.open')}
          </Button>
        </>
      }
    >
      <div className="l4a-preview-box selectable">{url}</div>
    </Dialog>
  );
}
