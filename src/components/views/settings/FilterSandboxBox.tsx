import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FlaskConical, Play, ShieldAlert } from 'lucide-react';
import type { AppConfig, FilterEvaluationTarget, FilterItemVerdict } from '../../../api/ipc';
import { Button, Callout, TextAreaField, TextField } from '../../m3/primitives';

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
  const [sandboxTitle, setSandboxTitle] = useState('');
  const [sandboxDesc, setSandboxDesc] = useState('');
  const [sandboxImage, setSandboxImage] = useState('');
  const [sandboxBusy, setSandboxBusy] = useState(false);
  const [sandboxResult, setSandboxResult] = useState<FilterItemVerdict | null>(null);

  const hasInput = Boolean(sandboxTitle.trim() || sandboxDesc.trim() || sandboxImage.trim());

  const handleRunSandbox = async () => {
    if (!hasInput) return;
    setSandboxBusy(true);
    try {
      if (dirty && !(await onSaveDraftFirst())) return;
      setSandboxResult(
        await onEvaluateSandbox({
          targetKey: `sandbox:${Date.now()}`,
          title: sandboxTitle.trim(),
          description: sandboxDesc.trim() || undefined,
          tags: [],
          imageSources: sandboxImage.trim() ? [sandboxImage.trim()] : [],
          bypassCache: true,
        }),
      );
    } finally {
      setSandboxBusy(false);
    }
  };

  const probFields: Array<[string, number | undefined]> = sandboxResult
    ? [
        ['score', sandboxResult.evaluatedScore],
        ['prob', sandboxResult.probabilities.prob],
        ['nsfw', sandboxResult.probabilities.nsfwProb],
        ['gore', sandboxResult.probabilities.goreProb],
        ['corpse', sandboxResult.probabilities.corpseProb],
        ['corpsePile', sandboxResult.probabilities.corpsePileProb],
        ['text', sandboxResult.probabilities.textProb],
        ['image', sandboxResult.probabilities.imageProb],
      ]
    : [];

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

      <TextAreaField
        label={t('filter.settings.sandboxDescInput')}
        rows={2}
        value={sandboxDesc}
        onChange={(e) => setSandboxDesc(e.target.value)}
      />

      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <Button
          variant="tonal"
          size="sm"
          disabled={busy || filterStatusBusy || sandboxBusy || !hasInput}
          icon={<Play size={14} />}
          onClick={() => void handleRunSandbox()}
        >
          {t(
            sandboxBusy
              ? 'filter.settings.sandboxRunning'
              : dirty
                ? 'filter.settings.sandboxSaveAndRunBtn'
                : 'filter.settings.sandboxRunBtn',
          )}
        </Button>
      </div>

      {sandboxResult && (
        <Callout
          icon={
            <ShieldAlert
              size={15}
              style={{
                color: sandboxResult.flagged ? 'var(--md-sys-color-error)' : 'var(--md-sys-color-primary)',
                flexShrink: 0,
                marginTop: 2,
              }}
            />
          }
        >
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6, flex: 1 }}>
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              <span className="md-pill" data-tone={sandboxResult.flagged ? 'error' : 'primary'}>
                {t(sandboxResult.flagged ? 'filter.settings.sandboxVerdictFlagged' : 'filter.settings.sandboxVerdictSafe')}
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
              {probFields
                .filter(([, val]) => val !== undefined)
                .map(([key, val]) => `${key}=${val!.toFixed(3)}`)
                .join(' · ')}
            </div>
          </div>
        </Callout>
      )}
    </div>
  );
}
