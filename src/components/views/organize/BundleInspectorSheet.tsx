import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ExternalLink, Lock, Trash2, Unlock } from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import { formatBytes } from '../../../utils/format';
import { Button, IconButton, Switch } from '../../m3/primitives';
import type { ExternalAddonFilter } from '../LibraryView';
import {
  BundleSheetBase,
  GroupStatusPill,
  HiddenMemberCountPill,
} from './OrganizeShared';
import type { FolderBadgeInfo } from './treeHelpers';

export interface BundleInspectorSheetProps {
  inspectedBundle: BundleRecord | null;
  addonsById: Map<string, AddonSummary>;
  namePreference: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  busy: boolean;
  folderBadge?: FolderBadgeInfo | null;
  onMoveToFolder?: (addonIds: string[]) => void;
  onRemoveFromFolder?: (addonIds: string[]) => void;
  onSelectContentTag?: (tag: string) => void;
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
  useIdiomaticWeaponNames = true,
  busy,
  folderBadge,
  onMoveToFolder,
  onRemoveFromFolder,
  onSelectContentTag,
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
  const [trackedBundleId, setTrackedBundleId] = useState<string | null>(
    inspectedBundle?.id ?? null,
  );
  const [bundleSheetTab, setBundleSheetTab] = useState<'members' | 'maps'>('members');

  const currentBundleId = inspectedBundle?.id ?? null;
  if (trackedBundleId !== currentBundleId) {
    setTrackedBundleId(currentBundleId);
    setBundleSheetTab('members');
  }

  return (
    <BundleSheetBase
      bundle={inspectedBundle}
      addonsById={addonsById}
      namePreference={namePreference}
      useIdiomaticWeaponNames={useIdiomaticWeaponNames}
      busy={busy}
      activeTab={bundleSheetTab}
      onTabChange={setBundleSheetTab}
      priorityOwner="bundle-inspector-sheet"
      folderBadge={folderBadge}
      onMoveToFolder={onMoveToFolder}
      onRemoveFromFolder={onRemoveFromFolder}
      onSelectContentTag={onSelectContentTag}
      onClose={onClose}
      onSelectAddon={onSelectAddon}
      onToggleSingle={onToggleSingle}
      onOpenInFileManager={onOpenInFileManager}
      onCopy={onCopy}
      renderHeaderTrailing={({ bundle }) => (
        <IconButton
          size="sm"
          variant={bundle.locked ? 'filled' : 'tonal'}
          label={bundle.locked ? t('organize.unlock') : t('organize.lock')}
          disabled={busy}
          onClick={() => onToggleBundleLock(bundle.id, !bundle.locked)}
        >
          {bundle.locked ? <Lock size={15} /> : <Unlock size={15} />}
        </IconButton>
      )}
      renderSummaryRow={({ bundle, summary, hiddenMemberCount, loadingIds }) => (
        <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
          <div className="md-chip-row">
            <span className="md-pill" data-tone="secondary">
              {t(`organize.bundleKind.${bundle.kind}`)}
            </span>
            <GroupStatusPill summary={summary} />
            <span className="md-pill" data-tone="surface">
              {formatBytes(summary.totalSize)}
            </span>
            <HiddenMemberCountPill count={hiddenMemberCount} />
          </div>
          {loadingIds.length > 0 && (
            <Switch
              compact
              checked={summary.allLoadingEnabled}
              disabled={busy}
              label={t('organize.toggleAll')}
              onChange={(next) => onBulkToggle(loadingIds, next)}
            />
          )}
        </div>
      )}
      renderFooter={({ bundle, sheetTitle, visibleMembers }) => (
        <>
          <Button
            variant="outlined"
            size="sm"
            icon={<ExternalLink size={14} />}
            onClick={() => {
              onOpenFilterInLibrary({
                label: sheetTitle,
                addonIds: visibleMembers.map((m) => m.id),
              });
              onClose();
            }}
          >
            {t('organize.filterInLibrary')}
          </Button>
          {bundle.kind === 'manual' && (
            <Button
              variant="text"
              tone="error"
              size="sm"
              disabled={busy}
              icon={<Trash2 size={14} />}
              onClick={() => {
                onDeleteBundle(bundle.id);
                onClose();
              }}
            >
              {t('common.delete')}
            </Button>
          )}
        </>
      )}
    />
  );
}
