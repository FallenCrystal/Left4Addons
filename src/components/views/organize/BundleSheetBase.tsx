import type { ReactNode } from 'react';
import { useId } from 'react';
import { useTranslation } from 'react-i18next';
import { Copy, Tag } from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  buildFilteredBundleMaps,
  resolveLibraryAddonCardFilter,
  type FilteredBundleMapItem,
} from '../../../utils/contentFilter';
import { formatBundleMemberLabel } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { ContentTagChips } from '../../m3/ContentTagChips';
import { Button, SideSheet, Tabs } from '../../m3/primitives';
import {
  resolveFilteredBundleContentTags,
  summarizeBundle,
  type BundleSummaryInfo,
} from '../library/helpers';
import { resolveBundleCardState, usePrioritizeFilterKeys } from './helpers';
import { SheetFolderSection } from './OrganizeHeaderShared';
import { OrganizeMemberRow } from './OrganizeMemberRow';
import type { FolderBadgeInfo } from './treeHelpers';

export function BundleMapsList({
  maps,
  onCopy,
}: {
  maps: readonly FilteredBundleMapItem[];
  onCopy: (code: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="l4a-list">
      {maps.map((entry, idx) => {
        const { map: m, coverMode, redactText } = entry;
        const mapTitle = redactText ? m.code : m.name;
        return (
          <div
            key={`${m.code}-${idx}`}
            className="l4a-list-row"
            style={{ minHeight: 56, cursor: 'default' }}
          >
            {m.imagePath && (
              <div className="l4a-list-thumb">
                <AddonCover
                  compact
                  src={m.imagePath}
                  title={mapTitle}
                  category="Map"
                  filterMode={coverMode}
                  evaluation={entry}
                />
              </div>
            )}
            <div className="l4a-list-main">
              <span className="md-title-small">{mapTitle}</span>
              <span
                className="md-body-small md-mono"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {m.code}
              </span>
            </div>
            <Button
              variant="tonal"
              size="sm"
              icon={<Copy size={13} />}
              title={t('detail.copyMapCode')}
              aria-label={`${t('detail.copyMapCode')} ${m.code}`}
              onClick={() => onCopy(m.code)}
            >
              {t('common.copy')}
            </Button>
          </div>
        );
      })}
    </div>
  );
}

export interface BundleSheetRenderContext {
  bundle: BundleRecord;
  sheetTitle: string;
  summary: BundleSummaryInfo;
  allMembers: AddonSummary[];
  visibleMembers: AddonSummary[];
  hiddenMemberCount: number;
  loadingIds: string[];
  workshopIds: string[];
}

export function BundleSheetBase({
  bundle,
  addonsById,
  namePreference,
  useIdiomaticWeaponNames = true,
  busy,
  activeTab,
  onTabChange,
  forceShowHiddenCards = false,
  priorityOwner,
  folderBadge,
  liveDownloads,
  showDirInMeta = true,
  closeOnSelectAddon = false,
  onMoveToFolder,
  onRemoveFromFolder,
  onSelectContentTag,
  onClose,
  onSelectAddon,
  onToggleSingle,
  onDownloadItem,
  onOpenInFileManager,
  onCopy,
  renderHeaderTrailing,
  renderSummaryRow,
  renderFooter,
}: {
  bundle: BundleRecord | null;
  addonsById: ReadonlyMap<string, AddonSummary>;
  namePreference: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  busy: boolean;
  activeTab: 'members' | 'maps';
  onTabChange: (tab: 'members' | 'maps') => void;
  forceShowHiddenCards?: boolean;
  priorityOwner: string;
  folderBadge?: FolderBadgeInfo | null;
  liveDownloads?: Record<string, LiveDownloadState>;
  showDirInMeta?: boolean;
  closeOnSelectAddon?: boolean;
  onMoveToFolder?: (addonIds: string[]) => void;
  onRemoveFromFolder?: (addonIds: string[]) => void;
  onSelectContentTag?: (tag: string) => void;
  onClose: () => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onDownloadItem?: (workshopId: string, title?: string) => void;
  onOpenInFileManager: (path: string) => void;
  onCopy: (text: string) => void;
  renderHeaderTrailing?: (ctx: BundleSheetRenderContext) => ReactNode;
  renderSummaryRow: (ctx: BundleSheetRenderContext) => ReactNode;
  renderFooter?: (ctx: BundleSheetRenderContext) => ReactNode;
}) {
  const { t } = useTranslation();
  const bundleTabsId = useId();
  const filterCtx = useContentFilterContext();

  const allMembers = bundle
    ? bundle.memberAddonIds
        .map((id) => addonsById.get(id))
        .filter((a): a is AddonSummary => Boolean(a))
    : [];
  const visibleMembers = allMembers.filter(
    (m) => !resolveLibraryAddonCardFilter(m, filterCtx, { forceShowHiddenCards }).hiddenCard,
  );
  usePrioritizeFilterKeys(
    forceShowHiddenCards ? allMembers : visibleMembers,
    bundle ? priorityOwner : '',
    { urgent: true },
  );

  const hiddenMemberCount = allMembers.length - visibleMembers.length;
  const summary = bundle ? summarizeBundle(visibleMembers) : null;
  const bundleCardState = bundle
    ? resolveBundleCardState(bundle, visibleMembers, allMembers, filterCtx, t, {
        forceShowHiddenCards,
      })
    : null;
  const sheetTitle = bundleCardState?.displayName ?? '';
  const bundleContentTags = bundleCardState
    ? resolveFilteredBundleContentTags(
        visibleMembers,
        bundleCardState.coverPres,
        filterCtx,
        forceShowHiddenCards,
      )
    : [];
  const filteredMaps = bundle
    ? buildFilteredBundleMaps(bundle, visibleMembers, allMembers, filterCtx)
    : [];
  const hasBundleMaps = filteredMaps.length > 0;
  const effectiveTab: 'members' | 'maps' = hasBundleMaps ? activeTab : 'members';

  const renderCtx: BundleSheetRenderContext | null =
    bundle && summary
      ? {
          bundle,
          sheetTitle,
          summary,
          allMembers,
          visibleMembers,
          hiddenMemberCount,
          loadingIds: summary.loading.map((m) => m.id),
          workshopIds: summary.workshopInstalled.map((m) => m.id),
        }
      : null;

  return (
    <SideSheet
      open={Boolean(bundle)}
      title={sheetTitle}
      onClose={onClose}
      headerTrailing={renderCtx ? renderHeaderTrailing?.(renderCtx) : undefined}
      footer={renderCtx ? renderFooter?.(renderCtx) : undefined}
    >
      {renderCtx && (
        <>
          {hasBundleMaps && (
            <Tabs
              compact
              idPrefix={bundleTabsId}
              value={effectiveTab}
              onChange={onTabChange}
              tabs={[
                {
                  value: 'members',
                  label: t('organize.members'),
                  count: visibleMembers.length,
                },
                {
                  value: 'maps',
                  label: t('detail.maps'),
                  count: filteredMaps.length,
                },
              ]}
            />
          )}

          <div
            className="md-sheet-body"
            role={hasBundleMaps ? 'tabpanel' : undefined}
            id={hasBundleMaps ? `${bundleTabsId}-panel-${effectiveTab}` : undefined}
            aria-labelledby={hasBundleMaps ? `${bundleTabsId}-tab-${effectiveTab}` : undefined}
          >
            {effectiveTab === 'members' ? (
              <>
                {renderSummaryRow(renderCtx)}

                {bundleContentTags.length > 0 && (
                  <div className="l4a-detail-tags-section">
                    <span className="l4a-detail-tags-label">
                      <Tag size={12} />
                      {t('detail.detectedContent')}
                    </span>
                    <ContentTagChips
                      tags={bundleContentTags}
                      useIdiomaticWeaponNames={useIdiomaticWeaponNames}
                      interactive={Boolean(onSelectContentTag)}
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

                {onMoveToFolder && (
                  <SheetFolderSection
                    badge={folderBadge}
                    busy={busy}
                    onMove={() => onMoveToFolder(renderCtx.bundle.memberAddonIds)}
                    onRemove={
                      onRemoveFromFolder && folderBadge
                        ? () => onRemoveFromFolder(renderCtx.bundle.memberAddonIds)
                        : undefined
                    }
                  />
                )}

                <div className="l4a-list">
                  {visibleMembers.length === 0 ? (
                    <div
                      style={{
                        padding: 20,
                        textAlign: 'center',
                        color: 'var(--md-sys-color-on-surface-variant)',
                      }}
                    >
                      {t('common.empty')}
                    </div>
                  ) : (
                    visibleMembers.map((member, idx) => (
                      <OrganizeMemberRow
                        key={member.id}
                        addon={member}
                        namePreference={namePreference}
                        busy={busy}
                        displayLabel={formatBundleMemberLabel(
                          member,
                          visibleMembers,
                          namePreference,
                          renderCtx.bundle.name,
                        )}
                        indexBadge={idx + 1}
                        showFileName
                        showDirInMeta={showDirInMeta}
                        forceShowHiddenCards={forceShowHiddenCards}
                        liveDownload={
                          member.workshopId ? liveDownloads?.[member.workshopId] : undefined
                        }
                        onDownloadItem={onDownloadItem}
                        onSelectAddon={(m) => {
                          if (closeOnSelectAddon) onClose();
                          onSelectAddon(m);
                        }}
                        onOpenInFileManager={onOpenInFileManager}
                        onToggleSingle={onToggleSingle}
                      />
                    ))
                  )}
                </div>
              </>
            ) : (
              <BundleMapsList maps={filteredMaps} onCopy={onCopy} />
            )}
          </div>
        </>
      )}
    </SideSheet>
  );
}
