import type {
  AddonDirType,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
} from '../../../api/ipc';
import {
  isAddonTitleRedacted,
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
  type BundleCoverPresentation,
  type FilterLookupSource,
} from '../../../utils/contentFilter';
import { compareContentTags } from '../../../utils/contentTags';
import { resolveAddonMetadataTitle } from '../../../utils/format';

export interface BundleSummaryInfo {
  installed: AddonSummary[];
  loading: AddonSummary[];
  workshopInstalled: AddonSummary[];
  enabledLoading: AddonSummary[];
  enabledInstalled: AddonSummary[];
  totalSize: number;
  firstPath: string | undefined;
  firstWorkshopId: string | undefined;
  hasDummyBypass: boolean;
  updateAvailable: boolean;
  removedUpstream: boolean;
  allLoadingEnabled: boolean;
  noneLoadingEnabled: boolean;
  primaryDir: AddonDirType | undefined;
}

export function isRemoteUnavailable(addon: AddonSummary): boolean {
  return (
    addon.remoteStatus === 'removed' ||
    addon.remoteStatus === 'private_or_unavailable'
  );
}

export function resolveLibraryMetadataTitle(
  addon: AddonSummary,
  namePreference: AddonNamePreference,
  filterCtx?: FilterLookupSource,
): string | undefined {
  if (filterCtx && isAddonTitleRedacted(addon, filterCtx)) {
    return undefined;
  }
  return resolveAddonMetadataTitle(
    addon,
    namePreference === 'addon_title' ? 'addon_title' : 'workshop_title',
  );
}

export function getInstalledBundleMembers(
  bundle: BundleRecord,
  addonsById: ReadonlyMap<string, AddonSummary>,
): AddonSummary[] {
  return bundle.memberAddonIds
    .map((id) => addonsById.get(id))
    .filter((addon): addon is AddonSummary => addon?.installState === 'installed');
}

export function canCollapseCampaignBundle(installedMembers: readonly AddonSummary[]): boolean {
  return (
    installedMembers.length >= 2 &&
    installedMembers.some(
      (member) =>
        member.maps.length > 0 ||
        member.categories.includes('Campaign') ||
        member.categories.includes('Map'),
    )
  );
}

export function summarizeBundle(allMembers: AddonSummary[]): BundleSummaryInfo {
  const installed = allMembers.filter((m) => m.installState === 'installed');
  const loading = installed.filter((m) => m.primaryDir === 'loading');
  const workshopInstalled = installed.filter((m) => m.primaryDir === 'workshop');
  const enabledLoading = loading.filter((m) => m.enabled);
  const enabledInstalled = installed.filter((m) => m.enabled);
  const totalSize = installed.reduce((acc, m) => acc + m.fileSize, 0);
  const firstPath = installed.find((m) => m.currentPath)?.currentPath;
  const firstWorkshopId = allMembers.find((m) => m.workshopId)?.workshopId;
  const hasDummyBypass = allMembers.some((m) => m.hasDummyBypass);
  const updateAvailable = allMembers.some((m) => m.updateAvailable);
  const removedUpstream = allMembers.some(isRemoteUnavailable);
  const allLoadingEnabled = loading.length > 0 && enabledLoading.length === loading.length;
  const noneLoadingEnabled = loading.length > 0 && enabledLoading.length === 0;
  const primaryDir: AddonDirType | undefined =
    loading.length > 0
      ? 'loading'
      : workshopInstalled.length > 0
        ? 'workshop'
        : undefined;

  return {
    installed,
    loading,
    workshopInstalled,
    enabledLoading,
    enabledInstalled,
    totalSize,
    firstPath,
    firstWorkshopId,
    hasDummyBypass,
    updateAvailable,
    removedUpstream,
    allLoadingEnabled,
    noneLoadingEnabled,
    primaryDir,
  };
}

export function collectBundleContentTags(members: readonly AddonSummary[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const member of members) {
    for (const tag of member.contentTags ?? []) {
      if (!seen.has(tag)) {
        seen.add(tag);
        out.push(tag);
      }
    }
  }
  return out.sort(compareContentTags);
}

export function resolveFilteredBundleContentTags(
  visibleMembers: readonly AddonSummary[],
  coverPres: Pick<BundleCoverPresentation, 'redactAuthor' | 'redactTitle' | 'blurWholeCard'>,
  filterCtx: FilterLookupSource,
  forceShowHiddenCards: boolean = false,
): string[] {
  if (coverPres.redactAuthor || coverPres.redactTitle || coverPres.blurWholeCard) {
    return [];
  }
  return collectBundleContentTags(
    visibleMembers.filter(
      (member) =>
        !shouldRedactAddonContentTags(
          resolveLibraryAddonCardFilter(member, filterCtx, { forceShowHiddenCards }),
          { includeHidden: !forceShowHiddenCards },
        ),
    ),
  );
}
