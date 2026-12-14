import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle } from 'lucide-react';
import { Button, Dialog } from '../../m3/primitives';

const HOTPLUG_NOTICE_COUNTDOWN_SECONDS = 5;

export interface HotplugNoticeDialogProps {
  busy: boolean;
  onBack: () => void;
  onConfirmEnable: () => void;
}

export function HotplugNoticeDialog({
  busy,
  onBack,
  onConfirmEnable,
}: HotplugNoticeDialogProps) {
  const { t } = useTranslation();
  const [remainingSeconds, setRemainingSeconds] = useState(HOTPLUG_NOTICE_COUNTDOWN_SECONDS);

  useEffect(() => {
    const timer = window.setInterval(() => {
      setRemainingSeconds((prev) => {
        if (prev <= 1) {
          window.clearInterval(timer);
          return 0;
        }
        return prev - 1;
      });
    }, 1000);
    return () => window.clearInterval(timer);
  }, []);

  const canEnable = remainingSeconds <= 0 && !busy;

  return (
    <Dialog
      open
      wide
      title={t('game.notice.title')}
      onClose={onBack}
      actions={
        <>
          <Button variant="outlined" onClick={onBack}>
            {t('game.notice.backBtn')}
          </Button>
          <Button variant="filled" disabled={!canEnable} onClick={onConfirmEnable}>
            {remainingSeconds > 0
              ? t('game.notice.enableCountdownBtn', { seconds: remainingSeconds })
              : t('game.notice.enableBtn')}
          </Button>
        </>
      }
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <div className="l4a-callout">
          <AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <span className="md-body-medium">{t('game.notice.p1')}</span>
        </div>
        <p className="md-body-medium" style={{ margin: 0, lineHeight: 1.6 }}>
          {t('game.notice.p2')}
        </p>
        <p
          className="md-body-small"
          style={{
            margin: 0,
            lineHeight: 1.6,
            color: 'var(--md-sys-color-on-surface-variant)',
          }}
        >
          {t('game.notice.p3')}
        </p>
      </div>
    </Dialog>
  );
}
