import { useTranslation } from 'react-i18next';
import { Download } from 'lucide-react';
import type { LiveDownloadState } from '../../../state/useAppController';
import { Button, Dialog } from '../../m3/primitives';

export interface MissingSubscriptionsDialogProps {
  missingSubs: string[] | null;
  liveDownloads: Record<string, LiveDownloadState>;
  onClose: () => void;
  onDownload: (workshopId: string) => void;
}

export function MissingSubscriptionsDialog({
  missingSubs,
  liveDownloads,
  onClose,
  onDownload,
}: MissingSubscriptionsDialogProps) {
  const { t } = useTranslation();

  return (
    <Dialog
      open={Boolean(missingSubs)}
      title={t('workshop.subscribedFound', { count: missingSubs?.length ?? 0 })}
      onClose={onClose}
      actions={
        <>
          <Button variant="text" onClick={onClose}>
            {t('common.close')}
          </Button>
          <Button
            variant="filled"
            disabled={(missingSubs ?? []).every((id) => Boolean(liveDownloads[id]))}
            icon={<Download size={15} />}
            onClick={() => {
              const ids = (missingSubs ?? []).filter((id) => !liveDownloads[id]);
              onClose();
              for (const id of ids) onDownload(id);
            }}
          >
            {t('common.download')} (
            {(missingSubs ?? []).filter((id) => !liveDownloads[id]).length})
          </Button>
        </>
      }
    >
      <div className="l4a-picker-list">
        {missingSubs?.map((id) => (
          <div key={id} className="l4a-picker-row" style={{ cursor: 'default' }}>
            <span className="md-body-medium md-mono" style={{ flex: 1 }}>
              #{id}
            </span>
            <Button
              variant="tonal"
              size="sm"
              disabled={Boolean(liveDownloads[id])}
              icon={<Download size={13} />}
              onClick={() => onDownload(id)}
            >
              {t('common.download')}
            </Button>
          </div>
        ))}
      </div>
    </Dialog>
  );
}
