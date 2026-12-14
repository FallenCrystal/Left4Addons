import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ExternalLink } from 'lucide-react';
import type { AddonNamePreference, AddonSummary } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  getAddonSearchRedaction,
} from '../../../utils/contentFilter';
import { Button, Dialog } from '../../m3/primitives';
import { DialogFooter } from './dialogPrimitives';

export function WorkshopToggleDialog({
  target,
  namePreference = 'workshop_title',
  busy,
  onClose,
  onMoveThenToggle,
  onToggleDirectly,
}: {
  target: { addon: AddonSummary; enabled: boolean } | null;
  namePreference?: AddonNamePreference;
  busy: boolean;
  onClose: () => void;
  onMoveThenToggle: (addon: AddonSummary, enabled: boolean) => Promise<void>;
  onToggleDirectly: (addon: AddonSummary, enabled: boolean) => Promise<void>;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  if (!target) return null;

  const redaction = getAddonSearchRedaction(target.addon, filterCtx);
  const targetLabel =
    redaction.redactTitle || redaction.redactMeta
      ? formatRedactedAddonLabel(target.addon.workshopId, t)
      : target.addon.currentFileName ||
        formatFilteredAddonTitle(target.addon, namePreference, filterCtx, t);

  return (
    <Dialog
      open={Boolean(target)}
      title={t('dialogs.workshopToggleTitle')}
      onClose={busy ? () => {} : onClose}
      actions={
        <DialogFooter
          confirmLabel={t('dialogs.moveFirst')}
          cancelDisabled={busy}
          confirmDisabled={busy}
          extraActions={
            <Button
              variant="outlined"
              disabled={busy}
              onClick={() => void onToggleDirectly(target.addon, target.enabled)}
            >
              {t('dialogs.toggleDirectly')}
            </Button>
          }
          onCancel={onClose}
          onConfirm={() => void onMoveThenToggle(target.addon, target.enabled)}
        />
      }
    >
      <div className="l4a-path-chip">
        <span className="md-mono l4a-truncate">{targetLabel}</span>
      </div>
    </Dialog>
  );
}

export function ExternalLinkDialog({
  url,
  onOpen,
  onClose,
}: {
  url: string | null;
  onOpen: (url: string) => Promise<boolean>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [opening, setOpening] = useState(false);
  const activeUrlRef = useRef<string | null>(url);
  useEffect(() => {
    activeUrlRef.current = url;
    return () => {
      activeUrlRef.current = null;
    };
  }, [url]);

  if (!url) return null;

  return (
    <Dialog
      open={Boolean(url)}
      title={t('dialogs.externalLinkTitle')}
      icon={<ExternalLink size={20} style={{ color: 'var(--md-sys-color-primary)' }} />}
      onClose={opening ? () => {} : onClose}
      actions={
        <DialogFooter
          confirmLabel={t('common.open')}
          cancelDisabled={opening}
          confirmDisabled={opening}
          onCancel={onClose}
          onConfirm={async () => {
            const targetUrl = url;
            setOpening(true);
            try {
              const ok = await onOpen(targetUrl);
              if (ok && activeUrlRef.current === targetUrl) onClose();
            } finally {
              if (activeUrlRef.current === targetUrl) setOpening(false);
            }
          }}
        />
      }
    >
      <div className="l4a-preview-box selectable">{url}</div>
    </Dialog>
  );
}
