import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FolderOpen } from 'lucide-react';
import type { AppConfig } from '../../../api/ipc';
import { Button, IconButton, TextField } from '../../m3/primitives';

export interface PathsSettingsSectionProps {
  config: AppConfig;
  effectiveConfig: AppConfig;
  onUpdateDraft: (updater: (curr: AppConfig) => AppConfig) => void;
  onDetectPath: () => Promise<string | null>;
  onOpenInFileManager: (path: string) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function PathsSettingsSection({
  config,
  effectiveConfig,
  onUpdateDraft,
  onDetectPath,
  onOpenInFileManager,
  onNotify,
}: PathsSettingsSectionProps) {
  const { t } = useTranslation();
  const [detecting, setDetecting] = useState(false);

  const handleDetect = async () => {
    setDetecting(true);
    try {
      const detected = await onDetectPath();
      if (detected) {
        const sep = detected.includes('\\') ? '\\' : '/';
        const normalized = detected.replace(/[\\/]+$/, '');
        onUpdateDraft((prev) => ({
          ...prev,
          loadingDir: normalized,
          workshopDir: `${normalized}${sep}workshop`,
        }));
        onNotify(t('settings.detected'));
      } else {
        onNotify(t('settings.notDetected'), 'error');
      }
    } finally {
      setDetecting(false);
    }
  };

  return (
    <section className="l4a-section-card">
      <TextField
        label={t('settings.loadingDir')}
        value={effectiveConfig.loadingDir}
        onChange={(e) => onUpdateDraft((d) => ({ ...d, loadingDir: e.target.value }))}
        trailing={
          <div className="l4a-row-wrap" style={{ gap: 4, flexWrap: 'nowrap' }}>
            {config.loadingDir && (
              <IconButton
                size="sm"
                label={t('common.openFolder')}
                onClick={() => onOpenInFileManager(config.loadingDir)}
              >
                <FolderOpen size={15} />
              </IconButton>
            )}
            <Button
              variant="tonal"
              size="sm"
              disabled={detecting}
              onClick={() => void handleDetect()}
            >
              {t('settings.autoDetect')}
            </Button>
          </div>
        }
      />
      <TextField
        label={t('settings.workshopDir')}
        value={effectiveConfig.workshopDir}
        onChange={(e) => onUpdateDraft((d) => ({ ...d, workshopDir: e.target.value }))}
        trailing={
          config.workshopDir ? (
            <IconButton
              size="sm"
              label={t('common.openFolder')}
              onClick={() => onOpenInFileManager(config.workshopDir)}
            >
              <FolderOpen size={15} />
            </IconButton>
          ) : undefined
        }
      />
    </section>
  );
}
