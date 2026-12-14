import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, Plus, RefreshCw, ShieldAlert, Trash2 } from 'lucide-react';
import type {
  AddonSummary,
  ExclusionDisplayLevel,
  FilterExclusionRecord,
  FilterItemVerdict,
} from '../../../api/ipc';
import type { ContentFilterContextValue } from '../../../state/ContentFilterContext';
import type { resolveLibraryAddonDetailFilter } from '../../../utils/contentFilter';
import { Button, Select, Switch } from '../../m3/primitives';

const EXCLUSION_LEVELS: ExclusionDisplayLevel[] = [
  'normal',
  'lazy_load',
  'blur_image',
  'hide_image',
  'hide_text',
];

export interface AddonDetailFilterSectionProps {
  addon: AddonSummary;
  busy: boolean;
  filterCtx: ContentFilterContextValue;
  exclusion?: FilterExclusionRecord;
  verdict?: FilterItemVerdict;
  detailFilter: ReturnType<typeof resolveLibraryAddonDetailFilter>;
  canBindFingerprint: boolean;
  activeFingerprint?: string;
}

export function AddonDetailFilterSection({
  addon,
  busy,
  filterCtx,
  exclusion,
  verdict,
  detailFilter,
  canBindFingerprint,
  activeFingerprint,
}: AddonDetailFilterSectionProps) {
  const { t } = useTranslation();
  const [trackedAddonId, setTrackedAddonId] = useState(addon.id);
  const [draftExclAddonId, setDraftExclAddonId] = useState<string | null>(null);
  const [draftLevel, setDraftLevel] = useState<ExclusionDisplayLevel>('lazy_load');
  const [draftBindFingerprint, setDraftBindFingerprint] = useState<boolean>(true);

  if (trackedAddonId !== addon.id) {
    setTrackedAddonId(addon.id);
    setDraftExclAddonId(null);
    setDraftLevel('lazy_load');
    setDraftBindFingerprint(true);
  }

  const { upsertFilterExclusion, deleteFilterExclusion } = filterCtx;

  const isSameDraftAddon = draftExclAddonId === addon.id;
  const effectiveDraftLevel: ExclusionDisplayLevel = exclusion
    ? exclusion.displayLevel
    : isSameDraftAddon
      ? draftLevel
      : 'lazy_load';
  const effectiveDraftBind: boolean = exclusion
    ? exclusion.bindFingerprint
    : !canBindFingerprint
      ? false
      : isSameDraftAddon
        ? draftBindFingerprint
        : true;

  return (
    <div className="l4a-filter-box">
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <ShieldAlert
            size={15}
            style={{ color: 'var(--md-sys-color-primary)', flexShrink: 0 }}
          />
          <span className="md-label-large">{t('filter.detailSectionTitle')}</span>
        </div>
        {exclusion && (
          <span
            className="md-pill"
            data-tone={exclusion.fingerprintValid ? 'primary' : 'error'}
          >
            {exclusion.fingerprintValid
              ? t(`filter.levels.${exclusion.displayLevel}`)
              : t('filter.exclusionInvalidPill')}
          </span>
        )}
      </div>

      {detailFilter.flagged && verdict && (
        <div className="l4a-callout">
          <ShieldAlert
            size={15}
            style={{ color: 'var(--md-sys-color-tertiary)', flexShrink: 0, marginTop: 2 }}
          />
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              <span className="md-label-medium">{t('filter.flaggedBannerTitle')}</span>
              <span className="md-pill" data-tone="tertiary">
                {t(`filter.decisionSource.${verdict.decisionSource}`)}
              </span>
              {detailFilter.imageSensitive && (
                <span className="md-pill" data-tone="secondary">
                  [{t('filter.modImageShort')}]
                </span>
              )}
              {detailFilter.textSensitive && (
                <span className="md-pill" data-tone="secondary">
                  [{t('filter.modTextShort')}]
                </span>
              )}
            </div>
            <span
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
            >
              {t('filter.scoreSummary', {
                score: verdict.evaluatedScore.toFixed(2),
                nsfw: verdict.probabilities.nsfwProb.toFixed(2),
                gore: verdict.probabilities.goreProb.toFixed(2),
              })}
            </span>
          </div>
        </div>
      )}

      {exclusion && !exclusion.fingerprintValid && (
        <div className="l4a-callout" data-tone="error">
          <AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6, flex: 1 }}>
            <span className="md-label-large">{t('filter.fingerprintInvalidBanner')}</span>
            <span className="md-body-small md-mono">
              {t('filter.fingerprintChangedDetail', {
                bound: exclusion.boundFingerprint?.slice(0, 12) ?? '—',
                current: (exclusion.currentFingerprint ?? activeFingerprint)?.slice(0, 12) ?? '—',
              })}
            </span>
            <div>
              <Button
                variant="filled"
                size="sm"
                disabled={busy || !canBindFingerprint}
                icon={<RefreshCw size={14} />}
                onClick={() =>
                  void upsertFilterExclusion({
                    addonId: addon.id,
                    displayLevel: exclusion.displayLevel,
                    bindFingerprint: canBindFingerprint,
                    note: exclusion.note,
                  })
                }
              >
                {t('filter.rebindFingerprint')}
              </Button>
            </div>
          </div>
        </div>
      )}

      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <span className="md-body-small">{t('filter.exclusionLevelLabel')}</span>
        <Select<ExclusionDisplayLevel>
          ariaLabel={t('filter.exclusionLevelLabel')}
          value={effectiveDraftLevel}
          disabled={busy}
          onChange={(nextLevel) => {
            setDraftExclAddonId(addon.id);
            setDraftLevel(nextLevel);
            if (exclusion) {
              void upsertFilterExclusion({
                addonId: addon.id,
                displayLevel: nextLevel,
                note: exclusion.note,
              });
            }
          }}
          options={EXCLUSION_LEVELS.map((lvl) => ({
            value: lvl,
            label: t(`filter.levels.${lvl}`),
          }))}
        />
      </div>

      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
          <span className="md-body-small">{t('filter.bindFingerprint')}</span>
          <span
            className="md-body-small md-mono"
            style={{ color: 'var(--md-sys-color-on-surface-variant)', fontSize: 11 }}
          >
            {activeFingerprint ? activeFingerprint.slice(0, 16) : t('filter.noFingerprintHint')}
          </span>
        </div>
        <Switch
          compact
          checked={effectiveDraftBind}
          disabled={busy || (!canBindFingerprint && !effectiveDraftBind)}
          label={t('filter.bindFingerprint')}
          onChange={(nextBind) => {
            setDraftExclAddonId(addon.id);
            setDraftBindFingerprint(nextBind);
            if (exclusion) {
              void upsertFilterExclusion({
                addonId: addon.id,
                displayLevel: exclusion.displayLevel,
                bindFingerprint: nextBind,
                note: exclusion.note,
              });
            }
          }}
        />
      </div>

      <div className="l4a-row-wrap" style={{ justifyContent: 'flex-end' }}>
        {exclusion ? (
          <Button
            variant="text"
            tone="error"
            size="sm"
            disabled={busy}
            icon={<Trash2 size={14} />}
            onClick={async () => {
              const ok = await deleteFilterExclusion(addon.id);
              if (ok) {
                setDraftExclAddonId(null);
                setDraftLevel('lazy_load');
                setDraftBindFingerprint(true);
              }
            }}
          >
            {t('filter.removeExclusion')}
          </Button>
        ) : (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            icon={<Plus size={14} />}
            onClick={() =>
              void upsertFilterExclusion({
                addonId: addon.id,
                displayLevel: effectiveDraftLevel,
                bindFingerprint: effectiveDraftBind && canBindFingerprint,
              })
            }
          >
            {t('filter.addExclusion')}
          </Button>
        )}
      </div>
    </div>
  );
}
