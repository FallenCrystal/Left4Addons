import { useTranslation } from 'react-i18next';
import {
  ExternalLink,
  FolderInput,
  FolderOpen,
  Layers,
  Lock,
  Map as MapIcon,
  Plus,
  Search,
  Trash2,
  Unlock,
  X,
} from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  formatFilteredBundleMemberLabel,
  formatRedactedAddonLabel,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { Button, EmptyState, IconButton, Switch } from '../../m3/primitives';
import type { ExternalAddonFilter } from '../LibraryView';
import { summarizeGroupMembers } from './helpers';
import { GroupStatusPill } from './OrganizeShared';

export interface BundlesTabProps {
  bundles: BundleRecord[];
  filteredBundles: BundleRecord[];
  addonsById: Map<string, AddonSummary>;
  bundleFolderLabels?: Map<string, string>;
  namePreference: AddonNamePreference;
  query: string;
  onQueryChange: (next: string) => void;
  busy: boolean;
  onCreateBundle: (preselectedIds?: string[]) => void;
  onInspectBundle: (bundleId: string) => void;
  onToggleBundleLock: (bundleId: string, locked: boolean) => void;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onMoveBundleToFolder?: (memberAddonIds: string[]) => void;
  onOpenInFileManager: (path: string) => void;
  onDeleteBundle: (bundleId: string) => void;
  onOpenFilterInLibrary: (filter: ExternalAddonFilter) => void;
}

export function BundlesTab({
  bundles,
  filteredBundles,
  addonsById,
  bundleFolderLabels,
  namePreference,
  query,
  onQueryChange,
  busy,
  onCreateBundle,
  onInspectBundle,
  onToggleBundleLock,
  onBulkToggle,
  onMoveBundleToFolder,
  onOpenInFileManager,
  onDeleteBundle,
  onOpenFilterInLibrary,
}: BundlesTabProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { revealCard } = filterCtx;

  const visibleEntries = filteredBundles
    .map((bundle) => {
      const allMembers = bundle.memberAddonIds
        .map((id) => addonsById.get(id))
        .filter((a): a is AddonSummary => Boolean(a));
      const visibleMembers = allMembers.filter(
        (m) => !resolveLibraryAddonCardFilter(m, filterCtx).hiddenCard,
      );
      return { bundle, allMembers, visibleMembers };
    })
    .filter(
      ({ allMembers, visibleMembers }) => allMembers.length === 0 || visibleMembers.length > 0,
    );

  return (
    <div className="l4a-organize-detail-pane">
      <div className="l4a-context-bar">
        <div className="l4a-context-bar-lead">
          <div className="l4a-context-bar-icon" aria-hidden="true">
            <Layers size={18} />
          </div>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div className="l4a-row-wrap" style={{ gap: 8 }}>
              <h2 className="md-title-medium">{t('organize.bundles')}</h2>
              <span className="md-pill" data-tone="secondary">
                {t('common.items', { count: visibleEntries.length })}
              </span>
            </div>
            <p
              className="md-body-small l4a-truncate"
              style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
            >
              {t('organize.bundlesHint')}
            </p>
          </div>
        </div>
        <Button
          variant="filled"
          size="sm"
          disabled={busy}
          icon={<Plus size={15} />}
          onClick={() => onCreateBundle([])}
        >
          {t('organize.newBundle')}
        </Button>
      </div>

      <div className="l4a-organize-subtoolbar">
        <div className="md-search-bar l4a-pane-search">
          <Search
            size={15}
            style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
          />
          <input
            className="md-search-input"
            value={query}
            onChange={(e) => onQueryChange(e.target.value)}
            placeholder={t('organize.searchBundles')}
            aria-label={t('common.search')}
          />
          {query && (
            <IconButton size="sm" label={t('common.clear')} onClick={() => onQueryChange('')}>
              <X size={14} />
            </IconButton>
          )}
        </div>
      </div>

      {visibleEntries.length === 0 ? (
        <EmptyState
          icon={<Layers size={26} />}
          title={bundles.length === 0 ? t('common.empty') : t('common.noResults')}
        />
      ) : (
        <div className="l4a-card-grid-wide">
          {visibleEntries.map(({ bundle, allMembers, visibleMembers }) => {
            const visibleMemberIds = visibleMembers.map((m) => m.id);
            const summary = summarizeGroupMembers(visibleMemberIds, addonsById);
            const toggleableIds = summary.loading.map((a) => a.id);
            const coverPres = resolveBundleCoverPresentation(visibleMembers, filterCtx, {
              allMembers,
              bundleCoverImage: bundle.coverImage,
              bundleName: bundle.name,
            });
            const bundleDisplayName =
              coverPres.redactTitle || coverPres.blurWholeCard
                ? formatRedactedAddonLabel(
                    visibleMembers.find((m) => m.workshopId)?.workshopId,
                    t,
                    coverPres.failureDisplay,
                  )
                : bundle.name;

            return (
              <article
                key={bundle.id}
                className="md-card l4a-bundle-card"
                data-clickable="true"
                data-muted={summary.loading.length > 0 && summary.noneEnabled ? 'true' : 'false'}
                data-blur-card={coverPres.blurWholeCard ? 'true' : 'false'}
                data-pending-eval={coverPres.pendingEvaluation ? 'true' : undefined}
              >
                <FilterCardOverlay
                  state={coverPres}
                  onReveal={() => {
                    for (const member of visibleMembers) {
                      revealCard(addonFilterKey(member.id));
                    }
                  }}
                />

                <div
                  className="l4a-blur-card-inner"
                  inert={coverPres.blurWholeCard || undefined}
                  aria-hidden={coverPres.blurWholeCard || undefined}
                >
                  <div className="l4a-addon-cover-wrap">
                    <div
                      className="l4a-card-trigger"
                      style={{ height: '100%' }}
                      onClick={() => onInspectBundle(bundle.id)}
                    >
                      <AddonCover
                        src={coverPres.src}
                        fallbackSrc={coverPres.fallbackSrc}
                        title={bundleDisplayName}
                        category="Campaign"
                        filterMode={coverPres.coverMode}
                        evaluation={coverPres.coverEvaluation}
                      />
                    </div>
                    <div className="l4a-cover-overlay-top">
                      <span className="md-pill" data-tone="secondary">
                        {t(`organize.bundleKind.${bundle.kind}`)}
                      </span>
                      <div className="l4a-row-wrap" style={{ gap: 6 }}>
                        <FilterFailureBadge state={coverPres} />
                        <GroupStatusPill summary={summary} />
                      </div>
                    </div>
                  </div>

                  <div className="l4a-addon-card-body">
                    <button
                      type="button"
                      className="l4a-card-trigger"
                      onClick={() => onInspectBundle(bundle.id)}
                    >
                      <div className="md-title-medium l4a-truncate">{bundleDisplayName}</div>
                      <div className="l4a-addon-meta" style={{ marginTop: 4 }}>
                        <span>{t('common.items', { count: visibleMembers.length })}</span>
                        {summary.totalSize > 0 && (
                          <>
                            <span>·</span>
                            <span>{formatBytes(summary.totalSize)}</span>
                          </>
                        )}
                        {bundle.maps.length > 0 && (
                          <>
                            <span>·</span>
                            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                              <MapIcon size={11} />
                              {bundle.maps.length}
                            </span>
                          </>
                        )}
                        {bundleFolderLabels?.get(bundle.id) && (
                          <>
                            <span>·</span>
                            <span className="l4a-truncate">
                              {bundleFolderLabels.get(bundle.id)}
                            </span>
                          </>
                        )}
                      </div>
                      {summary.members.length > 0 && (
                        <div className="l4a-member-preview">
                          {summary.members.slice(0, 3).map((m) => (
                            <span key={m.id} className="l4a-member-chip l4a-truncate">
                              {formatFilteredBundleMemberLabel(
                                m,
                                summary.members,
                                namePreference,
                                bundleDisplayName,
                                filterCtx,
                                t,
                              )}
                            </span>
                          ))}
                          {summary.members.length > 3 && (
                            <span className="l4a-member-chip">
                              {t('organize.moreMembers', { count: summary.members.length - 3 })}
                            </span>
                          )}
                        </div>
                      )}
                    </button>

                    <div className="l4a-addon-card-footer">
                      <div className="l4a-row-wrap" style={{ gap: 4 }}>
                        {toggleableIds.length > 0 && (
                          <Switch
                            compact
                            checked={summary.allEnabled}
                            disabled={busy}
                            label={t('organize.toggleAll')}
                            onChange={(next) => onBulkToggle(toggleableIds, next)}
                          />
                        )}
                        <IconButton
                          size="sm"
                          active={bundle.locked}
                          label={bundle.locked ? t('organize.unlock') : t('organize.lock')}
                          disabled={busy}
                          onClick={() => onToggleBundleLock(bundle.id, !bundle.locked)}
                        >
                          {bundle.locked ? <Lock size={14} /> : <Unlock size={14} />}
                        </IconButton>
                        {onMoveBundleToFolder && (
                          <IconButton
                            size="sm"
                            label={t('organize.moveToFolder')}
                            disabled={busy}
                            onClick={() => onMoveBundleToFolder(bundle.memberAddonIds)}
                          >
                            <FolderInput size={15} />
                          </IconButton>
                        )}
                        {summary.firstPath && (
                          <IconButton
                            size="sm"
                            label={t('common.openInExplorer')}
                            onClick={() => onOpenInFileManager(summary.firstPath!)}
                          >
                            <FolderOpen size={15} />
                          </IconButton>
                        )}
                        {bundle.kind === 'manual' && (
                          <IconButton
                            size="sm"
                            label={t('common.delete')}
                            disabled={busy}
                            onClick={() => onDeleteBundle(bundle.id)}
                          >
                            <Trash2 size={15} />
                          </IconButton>
                        )}
                      </div>
                      <Button
                        variant="text"
                        size="sm"
                        icon={<ExternalLink size={14} />}
                        onClick={() =>
                          onOpenFilterInLibrary({
                            label: bundleDisplayName,
                            addonIds: visibleMemberIds,
                          })
                        }
                      >
                        {t('organize.filterInLibrary')}
                      </Button>
                    </div>
                  </div>
                </div>
              </article>
            );
          })}
        </div>
      )}
    </div>
  );
}
