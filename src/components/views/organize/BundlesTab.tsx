import { useMemo, type MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ExternalLink,
  FolderInput,
  FolderOpen,
  Layers,
  Lock,
  Map as MapIcon,
  Plus,
  Trash2,
  Unlock,
} from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { formatFilteredBundleMemberLabel } from '../../../utils/contentFilter';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { Button, EmptyState, IconButton, Switch } from '../../m3/primitives';
import type { ExternalAddonFilter } from '../LibraryView';
import { summarizeBundle } from '../library/helpers';
import { resolveBundleCardState, usePrioritizeFilterKeys } from './helpers';
import {
  FolderBadgeChip,
  GroupStatusPill,
  OrganizeContextBar,
  OrganizeSearchField,
} from './OrganizeShared';
import type { FolderBadgeInfo } from './treeHelpers';

export interface BundleViewEntry {
  bundle: BundleRecord;
  allMembers: AddonSummary[];
  visibleMembers: AddonSummary[];
}

export interface BundlesTabProps {
  bundles: BundleRecord[];
  visibleEntries: BundleViewEntry[];
  getFolderBadge?: (bundleId: string) => FolderBadgeInfo | null;
  onSelectFolder?: (folderId: string) => void;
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
  onBundleContextMenu?: (e: ReactMouseEvent, entry: BundleViewEntry, displayName: string) => void;
}

export function BundlesTab({
  bundles,
  visibleEntries,
  getFolderBadge,
  onSelectFolder,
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
  onBundleContextMenu,
}: BundlesTabProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  const visibleAddons = useMemo(
    () => visibleEntries.flatMap((e) => e.visibleMembers),
    [visibleEntries],
  );
  usePrioritizeFilterKeys(visibleAddons, 'organize-bundles-tab');

  return (
    <div className="l4a-organize-detail-pane">
      <OrganizeContextBar
        icon={<Layers size={18} />}
        title={t('organize.bundles')}
        countLabel={t('common.items', { count: visibleEntries.length })}
        subtitle={t('organize.bundlesHint')}
        actions={
          <Button
            variant="filled"
            size="sm"
            disabled={busy}
            icon={<Plus size={15} />}
            onClick={() => onCreateBundle([])}
          >
            {t('organize.newBundle')}
          </Button>
        }
      />

      <div className="l4a-organize-subtoolbar">
        <OrganizeSearchField
          value={query}
          placeholder={t('organize.searchBundles')}
          onChange={onQueryChange}
        />
      </div>

      {visibleEntries.length === 0 ? (
        <EmptyState
          icon={<Layers size={26} />}
          title={bundles.length === 0 ? t('common.empty') : t('common.noResults')}
        />
      ) : (
        <div className="l4a-card-grid-wide">
          {visibleEntries.map((entry) => {
            const { bundle, allMembers, visibleMembers } = entry;
            const visibleMemberIds = visibleMembers.map((m) => m.id);
            const summary = summarizeBundle(visibleMembers);
            const toggleableIds = summary.loading.map((a) => a.id);
            const { coverPres, displayName, visibleMapsCount, revealAll } = resolveBundleCardState(
              bundle,
              visibleMembers,
              allMembers,
              filterCtx,
              t,
            );
            const folderBadge = getFolderBadge?.(bundle.id) ?? null;

            return (
              <article
                key={bundle.id}
                className="md-card l4a-bundle-card"
                data-clickable="true"
                data-muted={summary.noneLoadingEnabled ? 'true' : 'false'}
                data-blur-card={coverPres.blurWholeCard ? 'true' : 'false'}
                data-pending-eval={coverPres.pendingEvaluation ? 'true' : undefined}
                onContextMenu={
                  onBundleContextMenu && !coverPres.blurWholeCard
                    ? (e) => onBundleContextMenu(e, entry, displayName)
                    : undefined
                }
              >
                <FilterCardOverlay state={coverPres} onReveal={revealAll} />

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
                        title={displayName}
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
                      <div className="md-title-medium l4a-truncate">{displayName}</div>
                      <div className="l4a-addon-meta" style={{ marginTop: 4 }}>
                        <span>{t('common.items', { count: visibleMembers.length })}</span>
                        {summary.totalSize > 0 && (
                          <>
                            <span>·</span>
                            <span>{formatBytes(summary.totalSize)}</span>
                          </>
                        )}
                        {visibleMapsCount > 0 && (
                          <>
                            <span>·</span>
                            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                              <MapIcon size={11} />
                              {visibleMapsCount}
                            </span>
                          </>
                        )}
                      </div>
                      {visibleMembers.length > 0 && (
                        <div className="l4a-member-preview">
                          {visibleMembers.slice(0, 3).map((m) => (
                            <span key={m.id} className="l4a-member-chip l4a-truncate">
                              {formatFilteredBundleMemberLabel(
                                m,
                                visibleMembers,
                                namePreference,
                                displayName,
                                filterCtx,
                                t,
                              )}
                            </span>
                          ))}
                          {visibleMembers.length > 3 && (
                            <span className="l4a-member-chip">
                              {t('organize.moreMembers', { count: visibleMembers.length - 3 })}
                            </span>
                          )}
                        </div>
                      )}
                    </button>

                    {folderBadge && onSelectFolder && (
                      <div className="l4a-card-folder-row" style={{ marginTop: 6 }}>
                        <FolderBadgeChip
                          badge={folderBadge}
                          tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
                          onClick={() => onSelectFolder(folderBadge.id)}
                        />
                      </div>
                    )}

                    <div className="l4a-addon-card-footer">
                      <div className="l4a-row-wrap" style={{ gap: 4 }}>
                        {toggleableIds.length > 0 && (
                          <Switch
                            compact
                            checked={summary.allLoadingEnabled}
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
                            label: displayName,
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
