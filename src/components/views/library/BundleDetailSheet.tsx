import { useTranslation } from 'react-i18next';
import { ArrowRightLeft, FolderOpen, Layers, Pencil, Tag, Trash2 } from 'lucide-react';
import type {
  AddonDirType,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
} from '../../../utils/contentFilter';
import { formatBytes } from '../../../utils/format';
import { ContentTagChips } from '../../m3/ContentTagChips';
import { Button, Switch } from '../../m3/primitives';
import {
  BundleSheetBase,
  GroupStatusPill,
  HiddenMemberCountPill,
} from '../organize/OrganizeShared';
import type { FolderBadgeInfo } from '../organize/treeHelpers';
import { collectBundleContentTags } from './helpers';

export interface BundleDetailSheetProps {
  bundle: BundleRecord | null;
  addonsById: Map<string, AddonSummary>;
  namePreference: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  liveDownloads: Record<string, LiveDownloadState>;
  busy: boolean;
  bundleTab: 'members' | 'maps';
  forceShowHiddenCards?: boolean;
  folderBadge?: FolderBadgeInfo | null;
  onMoveToFolder?: (addonIds: string[]) => void;
  onRemoveFromFolder?: (addonIds: string[]) => void;
  onSelectContentTag?: (tag: string) => void;
  onBundleTabChange: (tab: 'members' | 'maps') => void;
  onClose: () => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onBatchToggle: (addonIds: string[], enabled: boolean) => void;
  onBatchRename: (addonIds: string[]) => void;
  onBatchMove: (addonIds: string[], targetDir: AddonDirType) => void;
  onBatchDelete: (addons: AddonSummary[]) => void;
  onDownloadItem: (workshopId: string, title?: string) => void;
  onOpenInFileManager: (path: string) => void;
  onCopy: (text: string) => void;
}

export function BundleDetailSheet({
  bundle,
  addonsById,
  namePreference,
  useIdiomaticWeaponNames = true,
  liveDownloads,
  busy,
  bundleTab,
  forceShowHiddenCards = false,
  folderBadge,
  onMoveToFolder,
  onRemoveFromFolder,
  onSelectContentTag,
  onBundleTabChange,
  onClose,
  onSelectAddon,
  onToggleSingle,
  onBatchToggle,
  onBatchRename,
  onBatchMove,
  onBatchDelete,
  onDownloadItem,
  onOpenInFileManager,
  onCopy,
}: BundleDetailSheetProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  return (
    <BundleSheetBase
      bundle={bundle}
      addonsById={addonsById}
      namePreference={namePreference}
      busy={busy}
      activeTab={bundleTab}
      onTabChange={onBundleTabChange}
      forceShowHiddenCards={forceShowHiddenCards}
      priorityOwner="bundle-detail"
      folderBadge={folderBadge}
      liveDownloads={liveDownloads}
      showDirInMeta={false}
      closeOnSelectAddon
      onMoveToFolder={onMoveToFolder}
      onRemoveFromFolder={onRemoveFromFolder}
      onClose={onClose}
      onSelectAddon={onSelectAddon}
      onToggleSingle={onToggleSingle}
      onDownloadItem={onDownloadItem}
      onOpenInFileManager={onOpenInFileManager}
      onCopy={onCopy}
      renderHeaderTrailing={({ summary, loadingIds }) =>
        loadingIds.length > 0 ? (
          <Switch
            checked={summary.allLoadingEnabled}
            disabled={busy}
            label={summary.allLoadingEnabled ? t('common.enabled') : t('common.disabled')}
            onChange={(next) => onBatchToggle(loadingIds, next)}
          />
        ) : undefined
      }
      renderSummaryRow={({
        bundle: currentBundle,
        summary,
        allMembers,
        visibleMembers,
        hiddenMemberCount,
      }) => {
        const coverPres = resolveBundleCoverPresentation(visibleMembers, filterCtx, {
          allMembers,
          bundleCoverImage: currentBundle.coverImage,
          bundleName: currentBundle.name,
          forceShowHiddenCards,
        });
        const bundleContentTags = collectBundleContentTags(
          visibleMembers.filter(
            (member) =>
              !shouldRedactAddonContentTags(
                resolveLibraryAddonCardFilter(member, filterCtx, { forceShowHiddenCards }),
                { includeHidden: !forceShowHiddenCards },
              ),
          ),
        );
        return (
          <>
            <div className="md-chip-row">
              <span className="md-pill" data-tone="secondary">
                <Layers size={12} />
                {t('library.bundleParts', { count: visibleMembers.length })}
              </span>
              <span className="md-pill" data-tone="surface">
                {formatBytes(summary.totalSize)}
              </span>
              <HiddenMemberCountPill count={hiddenMemberCount} />
              {summary.loading.length > 0 && <GroupStatusPill summary={summary} />}
            </div>

            {bundleContentTags.length > 0 &&
              !coverPres.redactAuthor &&
              !coverPres.redactTitle &&
              !coverPres.blurWholeCard && (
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
          </>
        );
      }}
      renderFooter={({ summary, visibleMembers, loadingIds, workshopIds }) => (
        <>
          {summary.firstPath && (
            <Button
              variant="tonal"
              size="sm"
              icon={<FolderOpen size={15} />}
              onClick={() => onOpenInFileManager(summary.firstPath!)}
            >
              {t('common.openInExplorer')}
            </Button>
          )}
          {loadingIds.length > 0 && (
            <Button
              variant="text"
              size="sm"
              disabled={busy}
              icon={<Pencil size={15} />}
              onClick={() => onBatchRename(loadingIds)}
            >
              {t('library.autoRename')}
            </Button>
          )}
          {workshopIds.length > 0 && (
            <Button
              variant="tonal"
              size="sm"
              disabled={busy}
              icon={<ArrowRightLeft size={15} />}
              onClick={() => onBatchMove(workshopIds, 'loading')}
            >
              {t('library.moveToLoading')}
            </Button>
          )}
          {visibleMembers.length > 0 && (
            <Button
              variant="text"
              tone="error"
              size="sm"
              disabled={busy}
              icon={<Trash2 size={15} />}
              onClick={() => onBatchDelete(visibleMembers)}
            >
              {t('common.delete')}
            </Button>
          )}
        </>
      )}
    />
  );
}
