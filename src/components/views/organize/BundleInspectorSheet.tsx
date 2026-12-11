import { useId, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ExternalLink, EyeOff, Lock, Trash2, Unlock } from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  buildFilteredBundleMaps,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatBundleMemberLabel, formatBytes } from '../../../utils/format';
import { Button, IconButton, SideSheet, Switch, Tabs } from '../../m3/primitives';
import type { ExternalAddonFilter } from '../LibraryView';
import { summarizeBundle } from '../library/helpers';
import { resolveFilteredBundleTitle, usePrioritizeFilterKeys } from './helpers';
import {
  BundleMapsList,
  GroupStatusPill,
  OrganizeMemberRow,
  SheetFolderSection,
} from './OrganizeShared';
import type { FolderBadgeInfo } from './treeHelpers';

export interface BundleInspectorSheetProps {
  inspectedBundle: BundleRecord | null;
  addonsById: Map<string, AddonSummary>;
  namePreference: AddonNamePreference;
  busy: boolean;
  folderBadge?: FolderBadgeInfo | null;
  onMoveToFolder?: (addonIds: string[]) => void;
  onRemoveFromFolder?: (addonIds: string[]) => void;
  onClose: () => void;
  onToggleBundleLock: (bundleId: string, locked: boolean) => void;
  onDeleteBundle: (bundleId: string) => void;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenFilterInLibrary: (filter: ExternalAddonFilter) => void;
  onCopy: (text: string) => void;
}

export function BundleInspectorSheet({
  inspectedBundle,
  addonsById,
  namePreference,
  busy,
  folderBadge,
  onMoveToFolder,
  onRemoveFromFolder,
  onClose,
  onToggleBundleLock,
  onDeleteBundle,
  onBulkToggle,
  onToggleSingle,
  onSelectAddon,
  onOpenInFileManager,
  onOpenFilterInLibrary,
  onCopy,
}: BundleInspectorSheetProps) {
  const { t } = useTranslation();
  const [trackedBundleId, setTrackedBundleId] = useState<string | null>(inspectedBundle?.id ?? null);
  const [bundleSheetTab, setBundleSheetTab] = useState<'members' | 'maps'>('members');
  const bundleTabsId = useId();
  const filterCtx = useContentFilterContext();

  const currentBundleId = inspectedBundle?.id ?? null;
  if (trackedBundleId !== currentBundleId) {
    setTrackedBundleId(currentBundleId);
    setBundleSheetTab('members');
  }

  const allMembers = inspectedBundle
    ? inspectedBundle.memberAddonIds
        .map((id) => addonsById.get(id))
        .filter((a): a is AddonSummary => Boolean(a))
    : [];
  const visibleMembers = allMembers.filter(
    (m) => !resolveLibraryAddonCardFilter(m, filterCtx).hiddenCard,
  );
  usePrioritizeFilterKeys(visibleMembers, 'bundle-inspector-sheet', { urgent: true });

  const hiddenMemberCount = allMembers.length - visibleMembers.length;
  const visibleMemberIds = visibleMembers.map((m) => m.id);
  const bundleSummary = inspectedBundle ? summarizeBundle(visibleMembers) : null;
  const coverPres = inspectedBundle
    ? resolveBundleCoverPresentation(visibleMembers, filterCtx, {
        allMembers,
        bundleCoverImage: inspectedBundle.coverImage,
        bundleName: inspectedBundle.name,
      })
    : null;
  const sheetTitle = inspectedBundle
    ? resolveFilteredBundleTitle(inspectedBundle, coverPres, visibleMembers, allMembers, t)
    : '';

  const filteredMaps = inspectedBundle
    ? buildFilteredBundleMaps(inspectedBundle, visibleMembers, allMembers, filterCtx)
    : [];
  const bundleToggleableIds = bundleSummary ? bundleSummary.loading.map((a) => a.id) : [];
  const hasBundleMaps = filteredMaps.length > 0;
  const activeBundleTab: 'members' | 'maps' = hasBundleMaps ? bundleSheetTab : 'members';

  return (
    <SideSheet
      open={Boolean(inspectedBundle)}
      title={sheetTitle}
      onClose={onClose}
      headerTrailing={
        inspectedBundle && (
          <IconButton
            size="sm"
            variant={inspectedBundle.locked ? 'filled' : 'tonal'}
            label={inspectedBundle.locked ? t('organize.unlock') : t('organize.lock')}
            disabled={busy}
            onClick={() => onToggleBundleLock(inspectedBundle.id, !inspectedBundle.locked)}
          >
            {inspectedBundle.locked ? <Lock size={15} /> : <Unlock size={15} />}
          </IconButton>
        )
      }
      footer={
        inspectedBundle && (
          <>
            <Button
              variant="outlined"
              size="sm"
              icon={<ExternalLink size={14} />}
              onClick={() => {
                onOpenFilterInLibrary({
                  label: sheetTitle,
                  addonIds: visibleMemberIds,
                });
                onClose();
              }}
            >
              {t('organize.filterInLibrary')}
            </Button>
            {inspectedBundle.kind === 'manual' && (
              <Button
                variant="text"
                tone="error"
                size="sm"
                disabled={busy}
                icon={<Trash2 size={14} />}
                onClick={() => {
                  onDeleteBundle(inspectedBundle.id);
                  onClose();
                }}
              >
                {t('common.delete')}
              </Button>
            )}
          </>
        )
      }
    >
      {inspectedBundle && bundleSummary && (
        <>
          {hasBundleMaps && (
            <Tabs
              compact
              idPrefix={bundleTabsId}
              value={activeBundleTab}
              onChange={setBundleSheetTab}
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
            id={hasBundleMaps ? `${bundleTabsId}-panel-${activeBundleTab}` : undefined}
            aria-labelledby={
              hasBundleMaps ? `${bundleTabsId}-tab-${activeBundleTab}` : undefined
            }
          >
            {activeBundleTab === 'members' ? (
              <>
                <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
                  <div className="md-chip-row">
                    <span className="md-pill" data-tone="secondary">
                      {t(`organize.bundleKind.${inspectedBundle.kind}`)}
                    </span>
                    <GroupStatusPill summary={bundleSummary} />
                    <span className="md-pill" data-tone="surface">
                      {formatBytes(bundleSummary.totalSize)}
                    </span>
                    {hiddenMemberCount > 0 && (
                      <span className="md-pill" data-tone="surface">
                        <EyeOff size={12} />
                        {t('filter.filteredCount', { count: hiddenMemberCount })}
                      </span>
                    )}
                  </div>
                  {bundleToggleableIds.length > 0 && (
                    <Switch
                      compact
                      checked={bundleSummary.allLoadingEnabled}
                      disabled={busy}
                      label={t('organize.toggleAll')}
                      onChange={(next) => onBulkToggle(bundleToggleableIds, next)}
                    />
                  )}
                </div>

                {onMoveToFolder && (
                  <SheetFolderSection
                    folderLabel={folderBadge?.pathLabel}
                    folderColor={folderBadge?.color}
                    busy={busy}
                    onMove={() => onMoveToFolder(inspectedBundle.memberAddonIds)}
                    onRemove={
                      onRemoveFromFolder
                        ? () => onRemoveFromFolder(inspectedBundle.memberAddonIds)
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
                    visibleMembers.map((addon, idx) => (
                      <OrganizeMemberRow
                        key={addon.id}
                        addon={addon}
                        namePreference={namePreference}
                        busy={busy}
                        displayLabel={formatBundleMemberLabel(
                          addon,
                          visibleMembers,
                          namePreference,
                          inspectedBundle.name,
                        )}
                        indexBadge={idx + 1}
                        showFileName
                        onSelectAddon={onSelectAddon}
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
