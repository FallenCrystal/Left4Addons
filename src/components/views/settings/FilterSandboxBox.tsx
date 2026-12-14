import { useId, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FlaskConical, Play, ShieldAlert } from 'lucide-react';
import type {
  AppConfig,
  FilterEvaluationTarget,
  FilterItemVerdict,
} from '../../../api/ipc';
import { Button, TextField } from '../../m3/primitives';

export interface FilterSandboxBoxProps {
  dirty: boolean;
  busy: boolean;
  filterStatusBusy: boolean;
  onSaveDraftFirst: () => Promise<AppConfig | null>;
  onEvaluateSandbox: (target: FilterEvaluationTarget) => Promise<FilterItemVerdict | null>;
}

export function FilterSandboxBox({
  dirty,
  busy,
  filterStatusBusy,
  onSaveDraftFirst,
  onEvaluateSandbox,
}: FilterSandboxBoxProps) {
  const { t } = useTranslation();
  const sandboxDescId = useId();
  const [sandboxTitle, setSandboxTitle] = useState('');
  const [sandboxDesc, setSandboxDesc] = useState('');
  const [sandboxImage, setSandboxImage] = useState('');
  const [sandboxBusy, setSandboxBusy] = useState(false);
  const [sandboxResult, setSandboxResult] = useState<FilterItemVerdict | null>(null);

  const handleRunSandbox = async () => {
    if (!sandboxTitle.trim() && !sandboxDesc.trim() && !sandboxImage.trim()) {
      return;
    }
    setSandboxBusy(true);
    try {
      if (dirty) {
        const saved = await onSaveDraftFirst();
        if (!saved) return;
      }
      const verdict = await onEvaluateSandbox({
        targetKey: `sandbox:${Date.now()}`,
        title: sandboxTitle.trim(),
        description: sandboxDesc.trim() || undefined,
        tags: [],
        imageSources: sandboxImage.trim() ? [sandboxImage.trim()] : [],
        bypassCache: true,
      });
      setSandboxResult(verdict);
    } finally {
      setSandboxBusy(false);
    }
  };

  return (
    <div className="l4a-filter-box">
      <div className="l4a-row-wrap" style={{ gap: 8 }}>
        <FlaskConical size={16} style={{ color: 'var(--md-sys-color-primary)' }} />
        <span className="md-title-small">{t('filter.settings.sandboxHeading')}</span>
      </div>

      <div className="l4a-filter-param-grid">
        <TextField
          label={t('filter.settings.sandboxTitleInput')}
          value={sandboxTitle}
          onChange={(e) => setSandboxTitle(e.target.value)}
        />
        <TextField
          label={t('filter.settings.sandboxImageInput')}
          placeholder="https://..."
          value={sandboxImage}
          onChange={(e) => setSandboxImage(e.target.value)}
        />
      </div>

      <div className="md-field">
        <label htmlFor={sandboxDescId} className="md-field-label">
          {t('filter.settings.sandboxDescInput')}
        </label>
        <textarea
          id={sandboxDescId}
          className="md-field-textarea"
          rows={2}
          value={sandboxDesc}
          onChange={(e) => setSandboxDesc(e.target.value)}
        />
      </div>

      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <Button
          variant="tonal"
          size="sm"
          disabled={
            busy ||
            filterStatusBusy ||
            sandboxBusy ||
            (!sandboxTitle.trim() && !sandboxDesc.trim() && !sandboxImage.trim())
          }
          icon={<Play size={14} />}
          onClick={() => void handleRunSandbox()}
        >
          {sandboxBusy
            ? t('filter.settings.sandboxRunning')
            : dirty
              ? t('filter.settings.sandboxSaveAndRunBtn')
              : t('filter.settings.sandboxRunBtn')}
        </Button>
      </div>

      {sandboxResult && (
        <div className="l4a-callout">
          <ShieldAlert
            size={15}
            style={{
              color: sandboxResult.flagged
                ? 'var(--md-sys-color-error)'
                : 'var(--md-sys-color-primary)',
              flexShrink: 0,
              marginTop: 2,
            }}
          />
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6, flex: 1 }}>
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              <span
                className="md-pill"
                data-tone={sandboxResult.flagged ? 'error' : 'primary'}
              >
                {sandboxResult.flagged
                  ? t('filter.settings.sandboxVerdictFlagged')
                  : t('filter.settings.sandboxVerdictSafe')}
              </span>
              <span className="md-pill" data-tone="secondary">
                {t(`filter.decisionSource.${sandboxResult.decisionSource}`)}
              </span>
              {sandboxResult.imageSensitive && (
                <span className="md-pill" data-tone="tertiary">
                  [{t('filter.modImageShort')}]
                </span>
              )}
              {sandboxResult.textSensitive && (
                <span className="md-pill" data-tone="tertiary">
                  [{t('filter.modTextShort')}]
                </span>
              )}
            </div>
            <div className="md-body-small md-mono selectable">
              {[
                `score=${sandboxResult.evaluatedScore.toFixed(3)}`,
                `prob=${sandboxResult.probabilities.prob.toFixed(3)}`,
                `nsfw=${sandboxResult.probabilities.nsfwProb.toFixed(3)}`,
                `gore=${sandboxResult.probabilities.goreProb.toFixed(3)}`,
                sandboxResult.probabilities.corpseProb !== undefined
                  ? `corpse=${sandboxResult.probabilities.corpseProb.toFixed(3)}`
                  : null,
                sandboxResult.probabilities.corpsePileProb !== undefined
                  ? `corpsePile=${sandboxResult.probabilities.corpsePileProb.toFixed(3)}`
                  : null,
                sandboxResult.probabilities.textProb !== undefined
                  ? `text=${sandboxResult.probabilities.textProb.toFixed(3)}`
                  : null,
                sandboxResult.probabilities.imageProb !== undefined
                  ? `image=${sandboxResult.probabilities.imageProb.toFixed(3)}`
                  : null,
              ]
                .filter(Boolean)
                .join(' · ')}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
