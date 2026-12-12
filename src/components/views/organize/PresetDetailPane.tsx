import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { Pencil, Play, SlidersHorizontal, Trash2 } from 'lucide-react';
import type { AddonNamePreference, AddonSummary, LoadoutProfile } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { resolveLibraryAddonCardFilter } from '../../../utils/contentFilter';
import { AddonCover } from '../../m3/AddonCover';
import { Button, EmptyState, IconButton } from '../../m3/primitives';
import { computeProfileDiff, usePrioritizeFilterKeys, type MemberRowBadge } from './helpers';
import {
  HiddenMemberCountPill,
  OrganizeMemberRow,
  OrganizePaneHero,
} from './OrganizeShared';

export interface PresetDetailPaneProps {
  profile: LoadoutProfile | null;
  addonsById: Map<string, AddonSummary>;
  loadingAddons: AddonSummary[];
  namePreference: AddonNamePreference;
  busy: boolean;
  onEditProfile: (profile: LoadoutProfile) => void;
  onDeleteProfile: (profileId: string) => void;
  onApplyProfile: (profileId: string) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onOpenInFileManager: (path: string) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
}

export function PresetDetailPane({
  profile,
  addonsById,
  loadingAddons,
  namePreference,
  busy,
  onEditProfile,
  onDeleteProfile,
  onApplyProfile,
  onSelectAddon,
  onOpenInFileManager,
  onToggleSingle,
}: PresetDetailPaneProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  const profileDiff = useMemo(
    () => (profile ? computeProfileDiff(profile, addonsById, loadingAddons) : null),
    [profile, addonsById, loadingAddons],
  );

  const priorityAddons = useMemo(() => {
    if (!profileDiff) return [];
    const list = [
      ...profileDiff.toEnable,
      ...profileDiff.toDisable,
      ...profileDiff.unchangedEnabled,
      ...profileDiff.skippedWorkshop,
    ];
    for (const id of profileDiff.missingIds) {
      const found = addonsById.get(id);
      if (found) list.push(found);
    }
    return list;
  }, [profileDiff, addonsById]);

  usePrioritizeFilterKeys(priorityAddons, 'organize-preset-pane', { urgent: true });

  const hiddenCount = useMemo(
    () =>
      priorityAddons.filter((a) => resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard).length,
    [priorityAddons, filterCtx],
  );

  if (!profile || !profileDiff) {
    return <EmptyState icon={<SlidersHorizontal size={26} />} title={t('common.empty')} />;
  }

  const noChange = profileDiff.toEnable.length === 0 && profileDiff.toDisable.length === 0;
  const sections: Array<{
    key: string;
    color: string;
    label: string;
    badge?: MemberRowBadge;
    items: AddonSummary[];
  }> = [
    {
      key: 'enable',
      color: 'var(--md-sys-color-primary)',
      label: t('organize.profileDiffEnable', { count: profileDiff.toEnable.length }),
      badge: { text: `+ ${t('common.enable')}`, tone: 'primary' },
      items: profileDiff.toEnable,
    },
    {
      key: 'disable',
      color: 'var(--md-sys-color-tertiary)',
      label: t('organize.profileDiffDisable', { count: profileDiff.toDisable.length }),
      badge: { text: `- ${t('common.disable')}`, tone: 'tertiary' },
      items: profileDiff.toDisable,
    },
    {
      key: 'keep',
      color: 'var(--md-sys-color-on-surface-variant)',
      label: t('organize.profileDiffKeep', { count: profileDiff.unchangedEnabled.length }),
      items: profileDiff.unchangedEnabled,
    },
    {
      key: 'skipped',
      color: 'var(--md-sys-color-tertiary)',
      label: t('organize.profileSkipped', { count: profileDiff.skippedWorkshop.length }),
      badge: { text: t('organize.statusWorkshop'), tone: 'tertiary' },
      items: profileDiff.skippedWorkshop,
    },
  ];

  return (
    <div className="l4a-organize-detail-pane">
      <OrganizePaneHero
        icon={<SlidersHorizontal size={22} />}
        title={profile.name}
        titleClassName="md-title-large"
        pills={
          <span className="md-pill" data-tone="secondary">
            {t('common.items', { count: profile.enabledAddonIds.length })}
          </span>
        }
        subtitle={
          profile.description ? (
            <p
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
            >
              {profile.description}
            </p>
          ) : null
        }
        meta={
          <div className="md-chip-row" style={{ marginTop: 6 }}>
            {noChange ? (
              <span className="md-pill" data-tone="primary">
                {t('organize.profileDiffNoChange')}
              </span>
            ) : (
              <>
                {profileDiff.toEnable.length > 0 && (
                  <span className="md-pill" data-tone="primary">
                    {t('organize.profileDiffEnable', { count: profileDiff.toEnable.length })}
                  </span>
                )}
                {profileDiff.toDisable.length > 0 && (
                  <span className="md-pill" data-tone="tertiary">
                    {t('organize.profileDiffDisable', { count: profileDiff.toDisable.length })}
                  </span>
                )}
              </>
            )}
            <span className="md-pill" data-tone="surface">
              {t('organize.profileDiffKeep', { count: profileDiff.unchangedEnabled.length })}
            </span>
            {profileDiff.skippedWorkshop.length > 0 && (
              <span className="md-pill" data-tone="tertiary">
                {t('organize.profileSkipped', { count: profileDiff.skippedWorkshop.length })}
              </span>
            )}
            {profileDiff.missingIds.length > 0 && (
              <span className="md-pill" data-tone="error">
                {t('organize.profileMissing', { count: profileDiff.missingIds.length })}
              </span>
            )}
            <HiddenMemberCountPill count={hiddenCount} />
          </div>
        }
        actions={
          <>
            <Button
              variant={noChange ? 'tonal' : 'filled'}
              size="sm"
              disabled={busy}
              icon={<Play size={14} />}
              onClick={() => onApplyProfile(profile.id)}
            >
              {t('common.apply')}
            </Button>
            <Button
              variant="tonal"
              size="sm"
              disabled={busy}
              icon={<Pencil size={14} />}
              onClick={() => onEditProfile(profile)}
            >
              {t('common.edit')}
            </Button>
            <IconButton
              size="sm"
              label={t('common.delete')}
              disabled={busy}
              onClick={() => onDeleteProfile(profile.id)}
            >
              <Trash2 size={15} />
            </IconButton>
          </>
        }
      />

      {sections.map(
        (sec) =>
          sec.items.length > 0 && (
            <section key={sec.key} className="l4a-organize-section">
              <span className="md-label-medium" style={{ color: sec.color }}>
                {sec.label}
              </span>
              <div className="l4a-list">
                {sec.items.map((addon) => (
                  <OrganizeMemberRow
                    key={addon.id}
                    addon={addon}
                    namePreference={namePreference}
                    busy={busy}
                    includeHiddenAsRedacted
                    badge={sec.badge}
                    onSelectAddon={onSelectAddon}
                    onOpenInFileManager={onOpenInFileManager}
                    onToggleSingle={onToggleSingle}
                  />
                ))}
              </div>
            </section>
          ),
      )}

      {profileDiff.missingIds.length > 0 && (
        <section className="l4a-organize-section">
          <span className="md-label-medium" style={{ color: 'var(--md-sys-color-error)' }}>
            {t('organize.missingInProfile')} ({profileDiff.missingIds.length})
          </span>
          <div className="l4a-list">
            {profileDiff.missingIds.map((missingId) => {
              const known = addonsById.get(missingId);
              if (known) {
                return (
                  <OrganizeMemberRow
                    key={known.id}
                    addon={known}
                    namePreference={namePreference}
                    busy={busy}
                    includeHiddenAsRedacted
                    badge={{ text: t('organize.memberMissing'), tone: 'error' }}
                    onSelectAddon={onSelectAddon}
                    onOpenInFileManager={onOpenInFileManager}
                  />
                );
              }
              return (
                <div
                  key={missingId}
                  className="l4a-list-row l4a-list-row-dense"
                  style={{ cursor: 'default' }}
                >
                  <div className="l4a-picker-thumb">
                    <AddonCover compact title={missingId} />
                  </div>
                  <div className="l4a-list-main">
                    <span className="md-title-small md-mono l4a-truncate">{missingId}</span>
                  </div>
                  <div className="l4a-list-trailing">
                    <span className="md-pill" data-tone="error">
                      {t('organize.memberMissing')}
                    </span>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      )}
    </div>
  );
}
