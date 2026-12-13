import { useEffect, useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { EyeOff, Pencil, Play, SlidersHorizontal, Trash2 } from 'lucide-react';
import type { AddonNamePreference, AddonSummary, LoadoutProfile } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  formatRedactedAddonLabel,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatAddonDisplayName } from '../../../utils/format';
import { Button, EmptyState } from '../../m3/primitives';
import { computeProfileDiff } from './helpers';
import { OrganizeMemberRow } from './OrganizeShared';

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
  const { prioritizeFilterTargets } = filterCtx;

  const profileDiff = useMemo(
    () => (profile ? computeProfileDiff(profile, addonsById, loadingAddons) : null),
    [profile, addonsById, loadingAddons],
  );

  const memberKeysSig = useMemo(() => {
    if (!profileDiff) return '';
    const keys: string[] = [];
    const seen = new Set<string>();
    const push = (id: string) => {
      const k = addonFilterKey(id);
      if (!seen.has(k)) {
        seen.add(k);
        keys.push(k);
      }
    };
    for (const a of [...profileDiff.toEnable, ...profileDiff.toDisable, ...profileDiff.unchangedEnabled]) {
      push(a.id);
    }
    for (const id of profileDiff.missingIds) {
      if (addonsById.has(id)) push(id);
    }
    return keys.join('\0');
  }, [profileDiff, addonsById]);

  useEffect(() => {
    prioritizeFilterTargets(memberKeysSig ? memberKeysSig.split('\0') : [], {
      urgent: true,
      owner: 'organize-preset-pane',
    });
    return () => {
      prioritizeFilterTargets([], { urgent: true, owner: 'organize-preset-pane' });
    };
  }, [memberKeysSig, prioritizeFilterTargets]);

  if (!profile || !profileDiff) {
    return <EmptyState icon={<SlidersHorizontal size={26} />} title={t('common.empty')} />;
  }

  const noChange = profileDiff.toEnable.length === 0 && profileDiff.toDisable.length === 0;
  const hiddenCount =
    profileDiff.toEnable.filter((a) => resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard)
      .length +
    profileDiff.toDisable.filter((a) => resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard)
      .length +
    profileDiff.unchangedEnabled.filter(
      (a) => resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard,
    ).length +
    profileDiff.missingIds.filter((id) => {
      const found = addonsById.get(id);
      return Boolean(found && resolveLibraryAddonCardFilter(found, filterCtx).hiddenCard);
    }).length;

  const previewMembers = profile.enabledAddonIds
    .map((id) => addonsById.get(id))
    .filter((a): a is AddonSummary => Boolean(a));

  return (
    <div className="l4a-organize-detail-pane">
      <div className="l4a-folder-banner">
        <div className="l4a-folder-banner-main">
          <div className="l4a-row-wrap" style={{ gap: 10 }}>
            <SlidersHorizontal size={20} style={{ color: 'var(--md-sys-color-primary)' }} />
            <h2 className="md-title-large l4a-truncate">{profile.name}</h2>
            <span className="md-pill" data-tone="primary">
              {t('common.items', { count: profile.enabledAddonIds.length })}
            </span>
          </div>
          {profile.description && (
            <p
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '4px 0 0' }}
            >
              {profile.description}
            </p>
          )}
          <div className="md-chip-row" style={{ marginTop: 10 }}>
            {noChange ? (
              <span className="md-pill" data-tone="surface">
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
            {profileDiff.missingIds.length > 0 && (
              <span className="md-pill" data-tone="error">
                {t('organize.profileMissing', { count: profileDiff.missingIds.length })}
              </span>
            )}
            {hiddenCount > 0 && (
              <span className="md-pill" data-tone="surface">
                <EyeOff size={12} />
                {t('filter.filteredCount', { count: hiddenCount })}
              </span>
            )}
          </div>
        </div>

        <div className="l4a-row-wrap" style={{ gap: 8, flexShrink: 0 }}>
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
            variant="outlined"
            size="sm"
            icon={<Pencil size={14} />}
            onClick={() => onEditProfile(profile)}
          >
            {t('common.edit')}
          </Button>
          <Button
            variant="text"
            tone="error"
            size="sm"
            disabled={busy}
            icon={<Trash2 size={14} />}
            onClick={() => onDeleteProfile(profile.id)}
          >
            {t('common.delete')}
          </Button>
        </div>
      </div>

      {previewMembers.length > 0 && (
        <div className="l4a-member-preview" style={{ marginTop: 0 }}>
          {previewMembers.slice(0, 6).map((m) => {
            const cardFilter = resolveLibraryAddonCardFilter(m, filterCtx);
            const shouldRedact =
              cardFilter.hiddenCard || cardFilter.redactTitle || cardFilter.blurWholeCard;
            return (
              <span key={m.id} className="l4a-member-chip l4a-truncate">
                {shouldRedact
                  ? formatRedactedAddonLabel(m.workshopId, t)
                  : formatAddonDisplayName(m, namePreference)}
              </span>
            );
          })}
          {previewMembers.length > 6 && (
            <span className="l4a-member-chip">
              {t('organize.moreMembers', { count: previewMembers.length - 6 })}
            </span>
          )}
        </div>
      )}

      {profileDiff.toEnable.length > 0 && (
        <section className="l4a-organize-section">
          <span className="md-label-medium" style={{ color: 'var(--md-sys-color-primary)' }}>
            {t('organize.profileDiffEnable', { count: profileDiff.toEnable.length })}
          </span>
          <div className="l4a-list">
            {profileDiff.toEnable.map((addon) => (
              <OrganizeMemberRow
                key={addon.id}
                addon={addon}
                namePreference={namePreference}
                busy={busy}
                includeHiddenAsRedacted
                badge={{ text: `+ ${t('common.enable')}`, tone: 'primary' }}
                onSelectAddon={onSelectAddon}
                onOpenInFileManager={onOpenInFileManager}
                onToggleSingle={onToggleSingle}
              />
            ))}
          </div>
        </section>
      )}

      {profileDiff.toDisable.length > 0 && (
        <section className="l4a-organize-section">
          <span className="md-label-medium" style={{ color: 'var(--md-sys-color-tertiary)' }}>
            {t('organize.profileDiffDisable', { count: profileDiff.toDisable.length })}
          </span>
          <div className="l4a-list">
            {profileDiff.toDisable.map((addon) => (
              <OrganizeMemberRow
                key={addon.id}
                addon={addon}
                namePreference={namePreference}
                busy={busy}
                includeHiddenAsRedacted
                badge={{ text: `- ${t('common.disable')}`, tone: 'tertiary' }}
                onSelectAddon={onSelectAddon}
                onOpenInFileManager={onOpenInFileManager}
                onToggleSingle={onToggleSingle}
              />
            ))}
          </div>
        </section>
      )}

      {profileDiff.unchangedEnabled.length > 0 && (
        <section className="l4a-organize-section">
          <span
            className="md-label-medium"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {t('organize.profileDiffKeep', { count: profileDiff.unchangedEnabled.length })}
          </span>
          <div className="l4a-list">
            {profileDiff.unchangedEnabled.map((addon) => (
              <OrganizeMemberRow
                key={addon.id}
                addon={addon}
                namePreference={namePreference}
                busy={busy}
                includeHiddenAsRedacted
                onSelectAddon={onSelectAddon}
                onOpenInFileManager={onOpenInFileManager}
                onToggleSingle={onToggleSingle}
              />
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
