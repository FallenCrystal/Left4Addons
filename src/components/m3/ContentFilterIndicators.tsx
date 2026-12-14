import type { ReactNode } from 'react';
import { AlertCircle, AlertTriangle, Eye, LoaderCircle, ShieldAlert } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { FilterItemVerdict } from '../../api/ipc';
import {
  formatDiagnosticVerdictBadge,
  type CardFilterState,
  type CoverFilterMode,
  type EffectiveModalities,
  type FilterEvaluationDisplay,
} from '../../utils/contentFilter';

export function FilterProgress({ size = 22 }: { size?: number }) {
  const { t } = useTranslation();
  return (
    <span
      className="l4a-filter-progress"
      role="progressbar"
      aria-label={t('filter.evaluatingMedia')}
    >
      <LoaderCircle size={size} className="md-spin" aria-hidden="true" />
    </span>
  );
}

export function FilterCardOverlay({
  state,
  onReveal,
}: {
  state: FilterEvaluationDisplay & { blurWholeCard: boolean };
  onReveal: () => void;
}) {
  const { t } = useTranslation();
  if (!state.blurWholeCard) return null;
  if (state.pendingEvaluation) {
    return (
      <div className="l4a-blur-card-overlay" data-pending="true">
        <FilterProgress />
      </div>
    );
  }

  const showFailureNotice = state.failureDisplay === 'notice';
  return (
    <button
      type="button"
      className="l4a-blur-card-overlay"
      onClick={(event) => {
        event.stopPropagation();
        onReveal();
      }}
    >
      <span className="l4a-blur-card-chip">
        {showFailureNotice ? <AlertCircle size={14} /> : <Eye size={14} />}
        {t(showFailureNotice ? 'filter.evalFailedReveal' : 'filter.blurCardOverlay')}
      </span>
    </button>
  );
}

export function FilterableItemFrame({
  as = 'article',
  className,
  innerClassName = 'l4a-blur-card-inner',
  clickable,
  selected,
  muted,
  state,
  onReveal,
  children,
}: {
  as?: 'article' | 'div';
  className: string;
  innerClassName?: string;
  clickable?: boolean;
  selected?: boolean;
  muted?: boolean;
  state: FilterEvaluationDisplay & { blurWholeCard: boolean };
  onReveal: () => void;
  children: ReactNode;
}) {
  const Tag = as;
  return (
    <Tag
      className={className}
      data-clickable={clickable ? 'true' : undefined}
      data-selected={selected !== undefined ? (selected ? 'true' : 'false') : undefined}
      data-muted={muted !== undefined ? (muted ? 'true' : 'false') : undefined}
      data-blur-card={state.blurWholeCard ? 'true' : 'false'}
      data-pending-eval={state.pendingEvaluation ? 'true' : undefined}
    >
      <FilterCardOverlay state={state} onReveal={onReveal} />
      <div
        className={innerClassName}
        inert={state.blurWholeCard || undefined}
        aria-hidden={state.blurWholeCard || undefined}
      >
        {children}
      </div>
    </Tag>
  );
}

export function FlaggedVerdictCallout({
  verdict,
  state,
  compact = false,
}: {
  verdict: FilterItemVerdict;
  state: Pick<EffectiveModalities, 'imageSensitive' | 'textSensitive'>;
  compact?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div className="l4a-callout">
      <ShieldAlert
        size={compact ? 15 : 16}
        style={{ color: 'var(--md-sys-color-tertiary)', flexShrink: 0, marginTop: 2 }}
      />
      <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <span className={compact ? 'md-label-medium' : 'md-label-large'}>
            {t('filter.flaggedBannerTitle')}
          </span>
          <span className="md-pill" data-tone="tertiary">
            {t(`filter.decisionSource.${verdict.decisionSource}`)}
          </span>
          {state.imageSensitive && (
            <span className="md-pill" data-tone="secondary">
              [{t('filter.modImageShort')}]
            </span>
          )}
          {state.textSensitive && (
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
  );
}

export function FilterFailureBadge({
  state,
}: {
  state: FilterEvaluationDisplay & { coverMode: CoverFilterMode; blurWholeCard?: boolean };
}) {
  const { t } = useTranslation();
  if (state.blurWholeCard || state.pendingEvaluation || !state.failureDisplay) return null;
  if (state.failureDisplay === 'as_flagged' && state.coverMode !== 'none') return null;

  const showFailureNotice = state.failureDisplay === 'notice';
  return (
    <span className="md-pill" data-tone={showFailureNotice ? 'surface' : 'tertiary'}>
      {showFailureNotice && <AlertCircle size={12} />}
      {t(showFailureNotice ? 'filter.evalFailed' : 'filter.sensitiveContent')}
    </span>
  );
}

export function FilterStatusPills({
  state,
  verdict,
  withExclusionPrefix = false,
}: {
  state: CardFilterState;
  verdict?: FilterItemVerdict | null;
  withExclusionPrefix?: boolean;
}) {
  const { t } = useTranslation();
  const levelLabel =
    state.exclusionActive &&
    state.exclusionDisplayLevel &&
    state.exclusionDisplayLevel !== 'normal'
      ? t(`filter.levels.${state.exclusionDisplayLevel}`)
      : null;
  return (
    <>
      <FilterFailureBadge state={state} />
      {levelLabel && (
        <span className="md-pill" data-tone="secondary">
          {withExclusionPrefix ? t('filter.exclusionBadge', { level: levelLabel }) : levelLabel}
        </span>
      )}
      {state.exclusionInvalidated && (
        <span className="md-pill" data-tone="error">
          <AlertTriangle size={11} />
          {t('filter.exclusionInvalidPill')}
        </span>
      )}
      {state.showDiagnosticBadge && verdict && (
        <span className="md-pill" data-tone="tertiary">
          {formatDiagnosticVerdictBadge(verdict, state, {
            imageTag: t('filter.modImageShort'),
            textTag: t('filter.modTextShort'),
          })}
        </span>
      )}
    </>
  );
}

export function RevealedDescription({
  state,
  description,
  showWhenUnrevealed = true,
}: {
  state: Pick<CardFilterState, 'isBlurCardRevealed' | 'redactDescription' | 'redactTitle'>;
  description?: string | null;
  showWhenUnrevealed?: boolean;
}) {
  const { t } = useTranslation();
  if (state.isBlurCardRevealed) {
    return (
      <div className="l4a-revealed-desc">
        {state.redactDescription
          ? t('filter.redactedDescription')
          : description?.trim() || t('filter.noDescription')}
      </div>
    );
  }
  if (showWhenUnrevealed && state.redactDescription && !state.redactTitle) {
    return <div className="l4a-revealed-desc">{t('filter.redactedDescription')}</div>;
  }
  return null;
}
