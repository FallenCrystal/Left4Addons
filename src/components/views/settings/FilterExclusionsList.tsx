import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, Eye, EyeOff, RefreshCw, Trash2 } from 'lucide-react';
import type {
  AddonId,
  AddonNamePreference,
  AddonSummary,
  ExclusionDisplayLevel,
  FilterExclusionRecord,
  UpsertFilterExclusionRequest,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { isAddonTitleRedacted } from '../../../utils/contentFilter';
import { formatAddonDisplayName } from '../../../utils/format';
import { Button, IconButton, Select } from '../../m3/primitives';

const EXCLUSION_LEVEL_OPTIONS: ExclusionDisplayLevel[] = [
  'normal',
  'lazy_load',
  'blur_image',
  'hide_image',
  'hide_text',
];

export interface FilterExclusionsListProps {
  addons: AddonSummary[];
  exclusions: FilterExclusionRecord[];
  namePreference: AddonNamePreference;
  busy: boolean;
  onUpsertExclusion: (request: UpsertFilterExclusionRequest) => Promise<boolean>;
  onDeleteExclusion: (addonId: AddonId) => Promise<boolean>;
  onSelectAddon?: (addon: AddonSummary) => void;
}

export function FilterExclusionsList({
  addons,
  exclusions,
  namePreference,
  busy,
  onUpsertExclusion,
  onDeleteExclusion,
  onSelectAddon,
}: FilterExclusionsListProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const [revealedExclusionIds, setRevealedExclusionIds] = useState<Set<string>>(new Set());

  const addonsById = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) map.set(a.id, a);
    return map;
  }, [addons]);

  const toggleRevealExclusionTitle = (addonId: string) => {
    setRevealedExclusionIds((prev) => {
      const next = new Set(prev);
      if (next.has(addonId)) next.delete(addonId);
      else next.add(addonId);
      return next;
    });
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
      <span className="md-title-small">
        {t('filter.settings.exclusionsHeading', { count: exclusions.length })}
      </span>

      {exclusions.length === 0 ? (
        <span
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('filter.settings.exclusionsEmpty')}
        </span>
      ) : (
        <div className="l4a-list">
          {exclusions.map((excl) => {
            const addon = addonsById.get(excl.addonId);
            const canBindFingerprint =
              addon?.installState === 'installed' && Boolean(addon.contentHash);
            const shouldRedactTitle =
              excl.displayLevel === 'hide_text' ||
              Boolean(addon && isAddonTitleRedacted(addon, filterCtx));
            const isTitleRevealed = revealedExclusionIds.has(excl.addonId);
            const rawLabel = addon
              ? formatAddonDisplayName(addon, namePreference)
              : excl.addonId;
            const widFromId =
              addon?.workshopId ??
              (excl.addonId.startsWith('ws:') ? excl.addonId.slice(3) : undefined);
            const redactedLabel = widFromId
              ? t('filter.redactedTitleWithId', { id: widFromId })
              : `${t('filter.redactedTitle')} · ${excl.addonId.slice(0, 16)}`;
            const label = shouldRedactTitle && !isTitleRevealed ? redactedLabel : rawLabel;

            return (
              <div
                key={excl.addonId}
                className="l4a-list-row l4a-list-row-dense"
                style={{ cursor: addon && onSelectAddon ? 'pointer' : 'default' }}
              >
                <button
                  type="button"
                  className="l4a-card-trigger l4a-list-main"
                  disabled={!addon || !onSelectAddon}
                  onClick={() => {
                    if (addon && onSelectAddon) onSelectAddon(addon);
                  }}
                >
                  <div className="l4a-row-wrap" style={{ gap: 6 }}>
                    <span className="md-title-small l4a-truncate">{label}</span>
                    {excl.bindFingerprint ? (
                      excl.fingerprintValid ? (
                        <span className="md-pill md-mono" data-tone="primary">
                          {t('filter.settings.fingerprintValidPill', {
                            hash: excl.boundFingerprint?.slice(0, 8) ?? '—',
                          })}
                        </span>
                      ) : (
                        <span className="md-pill" data-tone="error">
                          <AlertTriangle size={11} />
                          {t('filter.settings.fingerprintInvalidBadge')}
                        </span>
                      )
                    ) : (
                      <span className="md-pill" data-tone="surface">
                        {t('filter.settings.fingerprintUnboundPill')}
                      </span>
                    )}
                  </div>
                  <span
                    className="md-body-small md-mono"
                    style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                  >
                    {widFromId ? `#${widFromId}` : excl.addonId.slice(0, 20)}
                  </span>
                </button>

                <div className="l4a-list-trailing">
                  {shouldRedactTitle && Boolean(addon) && (
                    <IconButton
                      size="sm"
                      label={
                        isTitleRevealed ? t('filter.hideTitle') : t('filter.revealTitle')
                      }
                      onClick={() => toggleRevealExclusionTitle(excl.addonId)}
                    >
                      {isTitleRevealed ? <EyeOff size={15} /> : <Eye size={15} />}
                    </IconButton>
                  )}

                  <Select<ExclusionDisplayLevel>
                    ariaLabel={t('filter.exclusionLevelLabel')}
                    value={excl.displayLevel}
                    disabled={busy}
                    onChange={(nextLevel) =>
                      void onUpsertExclusion({
                        addonId: excl.addonId,
                        displayLevel: nextLevel,
                        note: excl.note,
                      })
                    }
                    options={EXCLUSION_LEVEL_OPTIONS.map((lvl) => ({
                      value: lvl,
                      label: t(`filter.levels.${lvl}`),
                    }))}
                  />

                  {excl.bindFingerprint && !excl.fingerprintValid && canBindFingerprint && (
                    <Button
                      variant="tonal"
                      size="sm"
                      disabled={busy}
                      icon={<RefreshCw size={13} />}
                      onClick={() =>
                        void onUpsertExclusion({
                          addonId: excl.addonId,
                          displayLevel: excl.displayLevel,
                          bindFingerprint: true,
                          note: excl.note,
                        })
                      }
                    >
                      {t('filter.settings.rebindShort')}
                    </Button>
                  )}

                  <IconButton
                    size="sm"
                    label={t('common.remove')}
                    disabled={busy}
                    onClick={() => void onDeleteExclusion(excl.addonId)}
                  >
                    <Trash2 size={15} />
                  </IconButton>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
