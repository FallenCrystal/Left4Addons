import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Layers } from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  getAddonSearchRedaction,
  getFilteredAddonFallbackCover,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatBytes, matchesAddonSearch } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { Button, Checkbox, FilterChip, SearchField } from '../../m3/primitives';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
  summarizeBundle,
} from '../../views/library/helpers';
import { resolveBundleFolderId } from '../../views/organize/treeHelpers';
import type { SelectionSetController } from './dialogHelpers';

type PickerFilterMode = 'all' | 'unorganized' | 'selected' | 'manual';

type PickerEntry =
  | { kind: 'addon'; key: string; addonIds: string[]; addon: AddonSummary; folderId: string | null; folderPath?: string }
  | {
      kind: 'bundle';
      key: string;
      addonIds: string[];
      bundle: BundleRecord;
      members: AddonSummary[];
      allKnownMembers: AddonSummary[];
      folderId: string | null;
      folderPath?: string;
    };

export interface AddonPickerProps {
  addons: AddonSummary[];
  bundles?: BundleRecord[];
  namePreference?: AddonNamePreference;
  missingIds?: string[];
  currentFolderId?: string;
  folderIdByAddonId?: ReadonlyMap<string, string>;
  folderPathByFolderId?: ReadonlyMap<string, string>;
  selection: SelectionSetController;
  allowSelectAll?: boolean;
  allowClear?: boolean;
}

export function AddonPicker({
  addons,
  bundles,
  namePreference = 'workshop_title',
  missingIds,
  currentFolderId,
  folderIdByAddonId,
  folderPathByFolderId,
  selection,
  allowSelectAll = true,
  allowClear = true,
}: AddonPickerProps) {
  const { selectedIds: selected, toggleId, toggleManyIds, selectMany, clearIds } = selection;
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const [filter, setFilter] = useState('');
  const [mode, setMode] = useState<PickerFilterMode>('all');

  const fullAddonsById = useMemo(() => new Map(addons.map((a) => [a.id, a])), [addons]);
  const nonHiddenAddons = useMemo(
    () => addons.filter((a) => !resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard),
    [addons, filterCtx],
  );

  const entries = useMemo<PickerEntry[]>(() => {
    const visibleAddonsById = new Map(nonHiddenAddons.map((a) => [a.id, a]));
    const claimed = new Set<string>();
    const out: PickerEntry[] = [];

    for (const bundle of bundles ?? []) {
      const installed = getInstalledBundleMembers(bundle, visibleAddonsById).filter((a) => !claimed.has(a.id));
      if (
        installed.length < 2 ||
        (!folderIdByAddonId && bundle.kind !== 'manual' && !canCollapseCampaignBundle(installed))
      ) {
        continue;
      }
      installed.forEach((m) => claimed.add(m.id));
      const allKnownMembers = bundle.memberAddonIds
        .map((id) => fullAddonsById.get(id))
        .filter((a): a is AddonSummary => Boolean(a));
      const fid = folderIdByAddonId ? resolveBundleFolderId(bundle, fullAddonsById, folderIdByAddonId) : null;
      out.push({
        kind: 'bundle',
        key: `bundle:${bundle.id}`,
        addonIds: installed.map((m) => m.id),
        bundle,
        members: installed,
        allKnownMembers: allKnownMembers.length > 0 ? allKnownMembers : installed,
        folderId: fid,
        folderPath: fid ? folderPathByFolderId?.get(fid) : undefined,
      });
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
      const priority = (e: PickerEntry) => (e.folderId === currentFolderId ? 0 : !e.folderId ? 1 : 2);
      out.sort((a, b) => priority(a) - priority(b));
    }
    return out;
  }, [nonHiddenAddons, fullAddonsById, bundles, folderIdByAddonId, folderPathByFolderId, currentFolderId]);

  const unorganizedCount = useMemo(() => entries.filter((e) => !e.folderId).length, [entries]);
  const selectedLogicalCount = useMemo(
    () =>
      entries.filter((e) => e.addonIds.some((id) => selected.has(id))).length +
      (missingIds?.filter((id) => selected.has(id)).length ?? 0),
    [entries, missingIds, selected],
  );

  const visible = useMemo(() => {
    const q = filter.trim();
    const qLower = q.toLowerCase();
    return entries.filter((entry) => {
      if (mode === 'selected' && !entry.addonIds.some((id) => selected.has(id))) return false;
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
          allMembers: entry.allKnownMembers,
          bundleCoverImage: entry.bundle.coverImage,
          bundleName: entry.bundle.name,
        });
        if (!coverPres.redactTitle && !coverPres.blurWholeCard && entry.bundle.name.toLowerCase().includes(qLower)) {
          return true;
        }
        return entry.members.some((m) => matchesAddonSearch(m, q, getAddonSearchRedaction(m, filterCtx)));
      }
      return matchesAddonSearch(entry.addon, q, getAddonSearchRedaction(entry.addon, filterCtx));
    });
  }, [entries, filter, mode, selected, filterCtx]);

  const hasMixedDirs = useMemo(
    () => nonHiddenAddons.some((a) => a.primaryDir === 'loading') && nonHiddenAddons.some((a) => a.primaryDir === 'workshop'),
    [nonHiddenAddons],
  );

  const handleToggleEntry = (ids: string[]) => (ids.length === 1 ? toggleId(ids[0]) : toggleManyIds(ids));

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <span className="md-field-label">{t('organize.pickAddons')}</span>
        <div className="l4a-row-wrap" style={{ gap: 4 }}>
          {allowSelectAll && visible.length > 0 && (
            <Button variant="text" size="sm" onClick={() => selectMany(visible.flatMap((e) => e.addonIds))}>
              {t('organize.pickerSelectVisible')}
            </Button>
          )}
          {allowClear && selectedLogicalCount > 0 && (
            <Button
              variant="text"
              size="sm"
              onClick={() => clearIds([...nonHiddenAddons.map((a) => a.id), ...(missingIds ?? [])])}
            >
              {t('organize.pickerClear')}
            </Button>
          )}
        </div>
      </div>

      <SearchField
        value={filter}
        onChange={setFilter}
        placeholder={t('library.searchPlaceholder')}
        ariaLabel={t('common.search')}
        clearLabel={t('common.clear')}
        iconSize={16}
      />

      <div className="md-chip-row">
        <FilterChip label={t('organize.pickerAll')} count={entries.length} selected={mode === 'all'} onClick={() => setMode('all')} />
        {folderIdByAddonId && (
          <FilterChip
            label={t('organize.pickerUnorganized')}
            count={unorganizedCount}
            selected={mode === 'unorganized'}
            onClick={() => setMode((m) => (m === 'unorganized' ? 'all' : 'unorganized'))}
          />
        )}
        <FilterChip
          label={t('organize.pickerSelected', { count: selectedLogicalCount })}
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
            <div key={id} className="l4a-picker-row" data-selected={checked ? 'true' : 'false'} onClick={() => toggleId(id)}>
              <Checkbox checked={checked} label={id} onChange={() => toggleId(id)} />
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
          <div style={{ padding: 24, textAlign: 'center', color: 'var(--md-sys-color-on-surface-variant)' }}>
            {t('common.noResults')}
          </div>
        ) : (
          visible.map((entry) => {
            const isInOtherFolder = Boolean(entry.folderId && entry.folderId !== currentFolderId && entry.folderPath);
            const row = (() => {
              if (entry.kind === 'bundle') {
                const summary = summarizeBundle(entry.members);
                const coverPres = resolveBundleCoverPresentation(entry.members, filterCtx, {
                  allMembers: entry.allKnownMembers,
                  bundleCoverImage: entry.bundle.coverImage,
                  bundleName: entry.bundle.name,
                });
                return {
                  checked: entry.addonIds.every((id) => selected.has(id)),
                  displayName:
                    coverPres.redactTitle || coverPres.blurWholeCard
                      ? formatRedactedAddonLabel(summary.firstWorkshopId, t, coverPres.failureDisplay)
                      : entry.bundle.name,
                  authorText: coverPres.redactAuthor ? t('filter.redactedAuthor') : coverPres.author || t('common.unknown'),
                  sizeBytes: summary.totalSize,
                  cover: {
                    src: coverPres.src,
                    fallbackSrc: coverPres.fallbackSrc,
                    category: 'Campaign',
                    filterMode: coverPres.coverMode,
                    evaluation: coverPres.coverEvaluation,
                  },
                  badgeState: coverPres,
                  partsCount: entry.members.length as number | null,
                  trailingLabel: summary.primaryDir
                    ? t(summary.primaryDir === 'loading' ? 'library.loadingDir' : 'library.workshopDir')
                    : null,
                };
              }
              const { addon } = entry;
              const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx);
              const searchRedaction = getAddonSearchRedaction(addon, filterCtx);
              return {
                checked: selected.has(addon.id),
                displayName: formatFilteredAddonTitle(addon, namePreference, filterCtx, t),
                authorText:
                  searchRedaction.redactMeta || cardFilter.blurWholeCard
                    ? t('filter.redactedAuthor')
                    : addon.author || t('common.unknown'),
                sizeBytes: addon.fileSize,
                cover: {
                  src: addon.coverImage,
                  fallbackSrc: getFilteredAddonFallbackCover(addon, filterCtx),
                  category: addon.categories[0],
                  filterMode: cardFilter.coverMode,
                  evaluation: cardFilter,
                },
                badgeState: cardFilter,
                partsCount: null,
                trailingLabel:
                  addon.installState !== 'installed'
                    ? t(addon.installState === 'missing_file' ? 'library.missingFile' : 'library.uninstalledKnown')
                    : addon.primaryDir
                      ? t(addon.primaryDir === 'loading' ? 'library.loadingDir' : 'library.workshopDir')
                      : null,
              };
            })();

            return (
              <div
                key={entry.key}
                className="l4a-picker-row"
                data-selected={row.checked ? 'true' : 'false'}
                onClick={() => handleToggleEntry(entry.addonIds)}
              >
                <Checkbox checked={row.checked} label={row.displayName} onChange={() => handleToggleEntry(entry.addonIds)} />
                <div className="l4a-picker-thumb">
                  <AddonCover compact {...row.cover} title={row.displayName} />
                </div>
                <div className="l4a-list-main">
                  {row.partsCount !== null ? (
                    <div className="l4a-row-wrap" style={{ gap: 6 }}>
                      <span className="md-pill" data-tone="secondary">
                        <Layers size={11} />
                        {t('library.bundleParts', { count: row.partsCount })}
                      </span>
                      <span className="md-title-small l4a-truncate">{row.displayName}</span>
                    </div>
                  ) : (
                    <span className="md-title-small l4a-truncate">{row.displayName}</span>
                  )}
                  <div className="l4a-addon-meta">
                    <span className="l4a-truncate">{row.authorText}</span>
                    <span>·</span>
                    <span>{formatBytes(row.sizeBytes)}</span>
                    <FilterFailureBadge state={row.badgeState} />
                  </div>
                </div>
                <div className="l4a-row-wrap" style={{ gap: 6, flexShrink: 0 }}>
                  {isInOtherFolder && (
                    <span className="md-pill" data-tone="tertiary">
                      {t('organize.pickerInOtherFolder', { folder: entry.folderPath })}
                    </span>
                  )}
                  {row.trailingLabel && (
                    <span className="md-pill" data-tone="surface">
                      {row.trailingLabel}
                    </span>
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
