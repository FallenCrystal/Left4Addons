import { useId, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  ArrowRightLeft,
  ArrowUpCircle,
  CloudOff,
  Copy,
  Download,
  ExternalLink,
  Folder,
  FolderOpen,
  Layers,
  Map as MapIcon,
  Pencil,
  ShieldCheck,
  Store,
  Tag,
  Trash2,
} from 'lucide-react';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  DependencyCheckResult,
  LoadPriorityState,
} from '../../api/ipc';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../state/useAppController';
import {
  buildFilteredAddonMaps,
  formatRedactedAddonLabel,
  getFilteredAddonFallbackCover,
  isAddonTitleRedacted,
  resolveAddonVerdict,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
  resolveLibraryAddonDetailFilter,
  shouldRedactAddonContentTags,
} from '../../utils/contentFilter';
import {
  buildSteamProtocolUrl,
  buildWorkshopUrl,
  formatAddonDisplayName,
  resolveAddonMetadataTitle,
} from '../../utils/format';
import { AddonCover } from '../m3/AddonCover';
import { ContentTagChips } from '../m3/ContentTagChips';
import { FilterFailureBadge } from '../m3/ContentFilterIndicators';
import { WorkshopDependenciesSection } from '../m3/WorkshopDependenciesSection';
import { Button, SideSheet, Switch, Tabs } from '../m3/primitives';
import { BundleMapsList, SheetFolderSection } from '../views/organize/OrganizeShared';
import {
  buildCohesiveFolderLookup,
  getFolderPathString,
  type FolderBadgeInfo,
} from '../views/organize/treeHelpers';
import { AddonDetailFilterSection } from './detail/AddonDetailFilterSection';
import {
  AddonDetailKvGrid,
  AddonDetailMetadataSection,
} from './detail/AddonDetailMetadataSection';
import { AddonDetailPrioritySection } from './detail/AddonDetailPrioritySection';
import { useAddonDetailFilterSync } from './detail/useAddonDetailFilterSync';

export interface AddonDetailSheetProps {
  addon: AddonSummary | null;
  addons?: AddonSummary[];
  liveDownloads?: Record<string, LiveDownloadState>;
  namePreference?: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  bundles: BundleRecord[];
  folders: AddonFolder[];
  folderBadge?: FolderBadgeInfo | null;
  loadPriority?: LoadPriorityState;
  busy: boolean;
  onClose: () => void;
  onToggle: (addon: AddonSummary, enabled: boolean) => void;
  onMove: (addon: AddonSummary) => void;
  onRename: (addon: AddonSummary) => void;
  onDelete: (addon: AddonSummary) => void;
  onDownload: (workshopId: string, title?: string) => void;
  onUpdate: (workshopId: string, title?: string) => void;
  onCheckDependencies?: (
    workshopId: string,
    options?: { silent?: boolean },
  ) => Promise<DependencyCheckResult | null>;
  onSelectAddon?: (addon: AddonSummary) => void;
  onSelectContentTag?: (tag: string) => void;
  onMoveToFolder: (addon: AddonSummary) => void;
  onRemoveFromFolder: (addonId: string) => void;
  onSaveLoadOrder?: (addonIds: string[]) => Promise<boolean>;
  onOpenLoadPriority?: () => void;
  onOpenExternal: (url: string) => void;
  onOpenInFileManager: (path: string) => void;
  onCopy: (text: string) => void;
}

export function AddonDetailSheet({
  addon,
  addons = [],
  liveDownloads = {},
  namePreference = 'workshop_title',
  useIdiomaticWeaponNames = true,
  bundles,
  folders,
  folderBadge,
  loadPriority,
  busy,
  onClose,
  onToggle,
  onMove,
  onRename,
  onDelete,
  onDownload,
  onUpdate,
  onCheckDependencies,
  onSelectAddon,
  onSelectContentTag,
  onMoveToFolder,
  onRemoveFromFolder,
  onSaveLoadOrder,
  onOpenLoadPriority,
  onOpenExternal,
  onOpenInFileManager,
  onCopy,
}: AddonDetailSheetProps) {
  const { t } = useTranslation();
  const [trackedAddonId, setTrackedAddonId] = useState<string | null>(addon?.id ?? null);
  const [tab, setTab] = useState<'info' | 'maps'>('info');
  const tabsId = useId();

  const currentAddonId = addon?.id ?? null;
  if (trackedAddonId !== currentAddonId) {
    setTrackedAddonId(currentAddonId);
    setTab('info');
  }

  const { addonsById, addonsByWid } = useMemo(() => {
    const byId = new Map<string, AddonSummary>();
    const byWid = new Map<string, AddonSummary>();
    for (const a of addons) {
      byId.set(a.id, a);
      if (a.workshopId) byWid.set(a.workshopId, a);
    }
    if (addon && !byId.has(addon.id)) {
      byId.set(addon.id, addon);
    }
    return { addonsById: byId, addonsByWid: byWid };
  }, [addon, addons]);

  const filterCtx = useContentFilterContext();
  const depCheck = useAddonDetailFilterSync({
    addon,
    addonsByWid,
    filterCtx,
    onCheckDependencies,
  });
  const { effectiveDependencies } = depCheck;

  if (!addon) return null;

  const installed = addon.installState === 'installed';
  const exclusion = filterCtx.exclusionsByAddonId.get(addon.id);
  const verdict = resolveAddonVerdict(addon, filterCtx) ?? undefined;
  const detailFilter = resolveLibraryAddonDetailFilter(addon, filterCtx);

  const canBindFingerprint = installed && Boolean(addon.contentHash);
  const activeFingerprint = installed ? addon.contentHash : exclusion?.currentFingerprint;

  const rawDisplayName = formatAddonDisplayName(addon, namePreference);
  const displayName = detailFilter.redactText
    ? formatRedactedAddonLabel(addon.workshopId, t, detailFilter.failureDisplay)
    : rawDisplayName;

  const titleRedactedForTasks =
    detailFilter.redactText || isAddonTitleRedacted(addon, filterCtx);
  const metadataTitle = titleRedactedForTasks
    ? undefined
    : resolveAddonMetadataTitle(
        addon,
        namePreference === 'addon_title' ? 'addon_title' : 'workshop_title',
      );
  const workshopTitle = addon.workshopTitle?.trim();
  const addonInfoTitle = addon.addonTitle?.trim();
  const hasMaps = addon.maps.length > 0;
  const activeTab: 'info' | 'maps' = hasMaps ? tab : 'info';
  const memberBundles = bundles.filter((b) => b.memberAddonIds.includes(addon.id));
  const resolvedFolderBadge: FolderBadgeInfo | null =
    folderBadge !== undefined
      ? folderBadge
      : (() => {
          const { cohesiveAddonFolder } = buildCohesiveFolderLookup(folders, bundles, addonsById);
          const fid = cohesiveAddonFolder.get(addon.id);
          const found = fid ? folders.find((f) => f.id === fid) : null;
          if (!found) return null;
          return {
            id: found.id,
            name: found.name,
            color: found.color,
            mode: found.mode,
            pathLabel: getFolderPathString(found.id, folders) ?? found.name,
          };
        })();
  const remoteUnavailable =
    addon.remoteStatus === 'removed' || addon.remoteStatus === 'private_or_unavailable';

  return (
    <SideSheet
      open={Boolean(addon)}
      title={displayName}
      onClose={onClose}
      headerTrailing={
        installed ? (
          <Switch
            checked={addon.enabled}
            disabled={busy}
            label={addon.enabled ? t('common.enabled') : t('common.disabled')}
            onChange={(next) => onToggle(addon, next)}
          />
        ) : undefined
      }
      footer={
        <>
          {installed && addon.primaryDir === 'loading' && (
            <Button
              variant="text"
              size="sm"
              disabled={busy}
              icon={<Pencil size={15} />}
              onClick={() => onRename(addon)}
            >
              {t('common.rename')}
            </Button>
          )}
          {installed && (
            <Button
              variant="tonal"
              size="sm"
              disabled={busy}
              icon={<ArrowRightLeft size={15} />}
              onClick={() => onMove(addon)}
            >
              {addon.primaryDir === 'loading'
                ? t('library.moveToWorkshop')
                : t('library.moveToLoading')}
            </Button>
          )}
          {addon.workshopId && !installed && !remoteUnavailable && (
            <Button
              variant="filled"
              size="sm"
              disabled={busy}
              icon={<Download size={15} />}
              onClick={() => onDownload(addon.workshopId!, metadataTitle)}
            >
              {t('common.download')}
            </Button>
          )}
          {addon.workshopId && installed && addon.updateAvailable && !remoteUnavailable && (
            <Button
              variant="filled"
              size="sm"
              disabled={busy}
              icon={<ArrowUpCircle size={15} />}
              onClick={() => onUpdate(addon.workshopId!, metadataTitle)}
            >
              {t('common.update')}
            </Button>
          )}
          <Button
            variant="text"
            tone="error"
            size="sm"
            disabled={busy}
            icon={<Trash2 size={15} />}
            onClick={() => onDelete(addon)}
          >
            {t('common.delete')}
          </Button>
        </>
      }
    >
      {hasMaps && (
        <Tabs
          compact
          idPrefix={tabsId}
          value={activeTab}
          onChange={setTab}
          tabs={[
            { value: 'info', label: t('detail.info') },
            { value: 'maps', label: t('detail.maps'), count: addon.maps.length },
          ]}
        />
      )}

      <div
        className="md-sheet-body"
        role={hasMaps ? 'tabpanel' : undefined}
        id={hasMaps ? `${tabsId}-panel-${activeTab}` : undefined}
        aria-labelledby={hasMaps ? `${tabsId}-tab-${activeTab}` : undefined}
      >
        {activeTab === 'info' ? (
          <>
            <div
              className="l4a-addon-cover-wrap"
              style={{ borderRadius: 'var(--md-sys-shape-corner-medium)' }}
            >
              <AddonCover
                src={addon.coverImage}
                fallbackSrc={getFilteredAddonFallbackCover(addon, filterCtx)}
                title={displayName}
                category={addon.categories[0]}
                filterMode={detailFilter.coverMode}
                evaluation={detailFilter}
                allowPeek={detailFilter.coverMode === 'blur'}
              />
              <div className="l4a-cover-overlay-top">
                <div className="l4a-status-pills">
                  <FilterFailureBadge state={detailFilter} />
                  {addon.primaryDir && (
                    <span className="md-pill" data-tone="surface">
                      {addon.primaryDir === 'loading' ? (
                        <Folder size={12} />
                      ) : (
                        <Store size={12} />
                      )}
                      {addon.primaryDir === 'loading'
                        ? t('library.loadingDir')
                        : t('library.workshopDir')}
                    </span>
                  )}
                  {addon.installState === 'uninstalled_known' && (
                    <span className="md-pill" data-tone="surface">
                      {t('library.uninstalledKnown')}
                    </span>
                  )}
                  {addon.installState === 'missing_file' && (
                    <span className="md-pill" data-tone="error">
                      <AlertTriangle size={12} />
                      {t('library.missingFile')}
                    </span>
                  )}
                  {addon.hasDummyBypass && (
                    <span className="md-pill" data-tone="primary">
                      <ShieldCheck size={12} />
                      {t('library.dummyBypass')}
                    </span>
                  )}
                  {addon.updateAvailable && (
                    <span className="md-pill" data-tone="tertiary">
                      <ArrowUpCircle size={12} />
                      {t('library.updateAvailable')}
                    </span>
                  )}
                  {addon.remoteStatus === 'removed' && (
                    <span className="md-pill" data-tone="error">
                      <CloudOff size={12} />
                      {t('library.removedUpstream')}
                    </span>
                  )}
                  {addon.remoteStatus === 'private_or_unavailable' && (
                    <span className="md-pill" data-tone="error">
                      <CloudOff size={12} />
                      {t('library.privateUpstream')}
                    </span>
                  )}
                </div>
              </div>
            </div>

            {(addon.currentPath || addon.workshopId) && (
              <div className="l4a-row-wrap">
                {addon.currentPath && installed && (
                  <Button
                    variant="tonal"
                    size="sm"
                    icon={<FolderOpen size={14} />}
                    onClick={() => onOpenInFileManager(addon.currentPath!)}
                  >
                    {t('common.openInExplorer')}
                  </Button>
                )}
                {addon.workshopId && (
                  <>
                    <Button
                      variant="outlined"
                      size="sm"
                      icon={<ExternalLink size={14} />}
                      onClick={() => onOpenExternal(buildSteamProtocolUrl(addon.workshopId!))}
                    >
                      {t('detail.openSteam')}
                    </Button>
                    <Button
                      variant="outlined"
                      size="sm"
                      icon={<ExternalLink size={14} />}
                      onClick={() => onOpenExternal(buildWorkshopUrl(addon.workshopId!))}
                    >
                      {t('detail.openWeb')}
                    </Button>
                    <Button
                      variant="text"
                      size="sm"
                      icon={<Copy size={14} />}
                      onClick={() => onCopy(addon.workshopId!)}
                    >
                      {addon.workshopId}
                    </Button>
                  </>
                )}
              </div>
            )}

            <AddonDetailKvGrid
              addon={addon}
              displayName={displayName}
              workshopTitle={workshopTitle}
              addonInfoTitle={addonInfoTitle}
              activeFingerprint={activeFingerprint}
              redactText={detailFilter.redactText}
              onCopy={onCopy}
            />

            {!detailFilter.redactText && addon.contentTags && addon.contentTags.length > 0 && (
              <div className="l4a-detail-tags-section">
                <span className="l4a-detail-tags-label">
                  <Tag size={12} />
                  {t('detail.detectedContent')}
                </span>
                <ContentTagChips
                  tags={addon.contentTags}
                  useIdiomaticWeaponNames={useIdiomaticWeaponNames}
                  interactive={
                    Boolean(onSelectContentTag) &&
                    !shouldRedactAddonContentTags(resolveLibraryAddonCardFilter(addon, filterCtx), {
                      includeHidden: true,
                    })
                  }
                  selectionMode="action"
                  onSelectTag={
                    onSelectContentTag
                      ? (tag) => {
                          onClose();
                          onSelectContentTag(tag);
                        }
                      : undefined
                  }
                />
              </div>
            )}

            {addon.categories.length > 0 && (
              <div className="l4a-detail-tags-section">
                {addon.contentTags && addon.contentTags.length > 0 && !detailFilter.redactText && (
                  <span className="l4a-detail-tags-label">{t('detail.categoriesLabel')}</span>
                )}
                <div className="md-chip-row">
                  {addon.categories.map((cat) => (
                    <span key={cat} className="md-pill" data-tone="secondary">
                      {t(`categories.${cat}`, { defaultValue: cat })}
                    </span>
                  ))}
                </div>
              </div>
            )}

            <div className="l4a-divider" />

            <SheetFolderSection
              badge={resolvedFolderBadge}
              busy={busy}
              gap={8}
              onMove={() => onMoveToFolder(addon)}
              onRemove={resolvedFolderBadge ? () => onRemoveFromFolder(addon.id) : undefined}
            />

            {installed && (
              <AddonDetailPrioritySection
                addon={addon}
                addons={addons}
                addonsById={addonsById}
                loadPriority={loadPriority}
                filterCtx={filterCtx}
                busy={busy}
                onClose={onClose}
                onSaveLoadOrder={onSaveLoadOrder}
                onOpenLoadPriority={onOpenLoadPriority}
              />
            )}

            {memberBundles.length > 0 && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                <span
                  className="md-label-medium"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  {t('detail.bundles')}
                </span>
                <div className="md-chip-row">
                  {memberBundles.map((b) => {
                    const bMembers = b.memberAddonIds
                      .map((id) => addonsById.get(id))
                      .filter((m): m is AddonSummary => Boolean(m));
                    const bPres = resolveBundleCoverPresentation(bMembers, filterCtx, {
                      allMembers: bMembers,
                      bundleCoverImage: b.coverImage,
                      bundleName: b.name,
                    });
                    const redactBundleChip =
                      titleRedactedForTasks || bPres.redactTitle || bPres.blurWholeCard;
                    return (
                      <span key={b.id} className="md-pill" data-tone="primary">
                        <Layers size={12} />
                        {redactBundleChip
                          ? formatRedactedAddonLabel(
                              addon.workshopId ?? bMembers.find((m) => m.workshopId)?.workshopId,
                              t,
                              detailFilter.failureDisplay ?? bPres.failureDisplay,
                            )
                          : b.name}
                      </span>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="l4a-divider" />

            <AddonDetailFilterSection
              addon={addon}
              busy={busy}
              filterCtx={filterCtx}
              exclusion={exclusion}
              verdict={verdict}
              detailFilter={detailFilter}
              canBindFingerprint={canBindFingerprint}
              activeFingerprint={activeFingerprint}
            />

            {(addon.workshopId || effectiveDependencies.length > 0) && (
              <WorkshopDependenciesSection
                label={t('detail.dependencies')}
                mutedLabel
                controller={depCheck}
                canManualCheck={Boolean(addon.workshopId && onCheckDependencies)}
                addonsByWid={addonsByWid}
                liveDownloads={liveDownloads}
                namePreference={namePreference}
                onDownload={onDownload}
                onSelectAddon={onSelectAddon}
              />
            )}

            <AddonDetailMetadataSection
              addon={addon}
              detailFilter={detailFilter}
              onOpenExternal={onOpenExternal}
              onCopy={onCopy}
            />
          </>
        ) : addon.maps.length === 0 ? (
          <div className="md-empty" style={{ padding: '40px 12px' }}>
            <div className="md-empty-icon">
              <MapIcon size={24} />
            </div>
            <div className="md-title-small">{t('detail.noMaps')}</div>
          </div>
        ) : (
          <BundleMapsList
            maps={buildFilteredAddonMaps(addon, filterCtx, detailFilter)}
            onCopy={onCopy}
          />
        )}
      </div>
    </SideSheet>
  );
}
