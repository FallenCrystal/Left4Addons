import { useTranslation } from 'react-i18next';
import type {
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  formatRedactedAddonLabel,
  getFilteredAddonFallbackCover,
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
} from '../../../utils/contentFilter';
import { formatAddonDisplayName } from '../../../utils/format';
import type { LiveDownloadState } from '../../../state/useAppController';
import { resolveBundleCardState } from '../organize/helpers';
import type { FolderBadgeInfo } from '../organize/treeHelpers';
import {
  isRemoteUnavailable,
  resolveFilteredBundleContentTags,
  summarizeBundle,
  type LibraryDisplayItem,
} from './helpers';

export type LibraryFolderBadgeInfo = FolderBadgeInfo;

export interface LibraryItemsViewProps {
  displayItems: LibraryDisplayItem[];
  namePreference: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  validSelectedIds: Set<string>;
  batchMode: boolean;
  liveDownloads: Record<string, LiveDownloadState>;
  busy: boolean;
  forceShowHiddenCards?: boolean;
  activeContentTag?: string;
  getFolderBadge?: (entry: LibraryDisplayItem) => LibraryFolderBadgeInfo | null;
  onOpenFolder?: (folderId: string) => void;
  getPriorityRank?: (entry: LibraryDisplayItem) => number | null;
  onSelectContentTag?: (tag: string) => void;
  onToggleSelect: (id: string) => void;
  onToggleSelectMany: (ids: string[]) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onInspectBundle: (bundleId: string) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onBatchToggle: (addonIds: string[], enabled: boolean) => void;
  onDownloadItem: (workshopId: string, title?: string) => void;
  onOpenInFileManager: (path: string) => void;
}

export function useLibraryBundleItemState({
  bundle,
  allMembers,
  allKnownMembers,
  visibleMembers,
  validSelectedIds,
  forceShowHiddenCards,
}: {
  bundle: BundleRecord;
  allMembers: AddonSummary[];
  allKnownMembers: AddonSummary[];
  visibleMembers: AddonSummary[];
  validSelectedIds: ReadonlySet<string>;
  forceShowHiddenCards: boolean;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const summary = summarizeBundle(allMembers);
  const visibleSummary = summarizeBundle(visibleMembers);
  const visibleIds = visibleMembers.map((m) => m.id);
  const selected = visibleIds.length > 0 && visibleIds.every((id) => validSelectedIds.has(id));
  const loadingIds = visibleSummary.loading.map((m) => m.id);
  const muted = visibleSummary.installed.length > 0 && visibleSummary.enabledInstalled.length === 0;
  const { coverPres, displayName, visibleMapsCount, revealAll } = resolveBundleCardState(
    bundle,
    visibleMembers,
    allKnownMembers,
    filterCtx,
    t,
    { forceShowHiddenCards },
  );
  const authorText = coverPres.redactAuthor
    ? t('filter.redactedAuthor')
    : coverPres.author || t('common.unknown');
  const contentTags = resolveFilteredBundleContentTags(
    visibleMembers,
    coverPres,
    filterCtx,
    forceShowHiddenCards,
  );

  return {
    summary,
    visibleSummary,
    visibleIds,
    selected,
    loadingIds,
    muted,
    firstPath: visibleSummary.firstPath,
    coverPres,
    bundleDisplayName: displayName,
    visibleMapsCount,
    authorText,
    contentTags,
    revealAll,
  };
}

export function useLibraryAddonItemState({
  addon,
  namePreference,
  forceShowHiddenCards,
}: {
  addon: AddonSummary;
  namePreference: AddonNamePreference;
  forceShowHiddenCards: boolean;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const cardKey = addonFilterKey(addon.id);
  const verdict = filterCtx.verdicts[cardKey];
  const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx, {
    forceShowHiddenCards,
  });
  const displayName = cardFilter.redactTitle
    ? formatRedactedAddonLabel(addon.workshopId, t, cardFilter.failureDisplay)
    : formatAddonDisplayName(addon, namePreference);
  const authorText = cardFilter.redactMeta
    ? t('filter.redactedAuthor')
    : addon.author || t('common.unknown');
  const description = addon.addonInfo.addondescription ?? addon.addonInfo.description;
  const contentTags = shouldRedactAddonContentTags(cardFilter) ? undefined : addon.contentTags;

  return {
    filterCtx,
    cardKey,
    verdict,
    cardFilter,
    fallbackCoverSrc: getFilteredAddonFallbackCover(addon, filterCtx),
    displayName,
    authorText,
    description,
    contentTags,
    installed: addon.installState === 'installed',
    remoteUnavailable: isRemoteUnavailable(addon),
    reveal: () => filterCtx.revealCard(cardKey),
  };
}
