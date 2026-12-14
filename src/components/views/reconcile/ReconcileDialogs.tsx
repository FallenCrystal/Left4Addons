import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, Folder, HelpCircle, Info, Store } from 'lucide-react';
import type {
  ReconcileAction,
  ReconcileBatchItem,
  ReconcileIssue,
  ReconcileIssueKind,
} from '../../../api/ipc';
import { Button, Dialog } from '../../m3/primitives';
import { ReconcileKindPill } from './ReconcileIssueRow';

const ALL_ISSUE_KINDS: ReconcileIssueKind[] = [
  'dummy_overwritten_by_game_update',
  'new_workshop_auto_download',
  'duplicate_identical_vpk',
  'orphan_dummy',
  'stale_dummy_metadata',
  'disabled_workshop_conflict',
];

const ALL_ACTIONS: ReconcileAction[] = [
  'adopt_workshop_update',
  'keep_local_and_regenerate_dummy',
  'keep_workshop_delete_loading',
  'import_to_loading_and_create_dummy',
  'leave_in_workshop',
  'remove_orphan_dummy',
  'refresh_dummy',
  'enable_workshop_file',
  'ignore',
];

export interface PendingConfirmTarget {
  issue: ReconcileIssue;
  title: string;
  action: ReconcileAction;
}

export function ReconcileConfirmDialog({
  pendingConfirm,
  busy,
  formatSafePathLabel,
  onClose,
  onConfirm,
}: {
  pendingConfirm: PendingConfirmTarget | null;
  busy: boolean;
  formatSafePathLabel: (path: string, issue: ReconcileIssue) => string;
  onClose: () => void;
  onConfirm: (target: PendingConfirmTarget) => Promise<void>;
}) {
  const { t } = useTranslation();

  return (
    <Dialog
      open={Boolean(pendingConfirm)}
      title={t('reconcile.confirmTitle')}
      icon={
        <AlertTriangle
          size={20}
          style={{
            color:
              pendingConfirm?.action === 'keep_workshop_delete_loading'
                ? 'var(--md-sys-color-error)'
                : 'var(--md-sys-color-primary)',
          }}
        />
      }
      onClose={onClose}
      actions={
        pendingConfirm && (
          <>
            <Button variant="text" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button
              variant="filled"
              tone={
                pendingConfirm.action === 'keep_workshop_delete_loading' ||
                pendingConfirm.action === 'remove_orphan_dummy'
                  ? 'error'
                  : 'default'
              }
              disabled={busy}
              onClick={async () => {
                const target = pendingConfirm;
                onClose();
                await onConfirm(target);
              }}
            >
              {t(`reconcile.actions.${pendingConfirm.action}`)}
            </Button>
          </>
        )
      }
    >
      {pendingConfirm && (
        <>
          <div className="l4a-row-wrap">
            <ReconcileKindPill kind={pendingConfirm.issue.kind} />
            <span className="md-title-medium">{pendingConfirm.title}</span>
          </div>
          {(pendingConfirm.issue.loadingPath || pendingConfirm.issue.workshopPath) && (
            <div className="l4a-path-compare">
              {pendingConfirm.issue.loadingPath && (
                <span className="l4a-path-chip">
                  <Folder size={13} style={{ color: 'var(--md-sys-color-primary)' }} />
                  <span className="md-mono">
                    {formatSafePathLabel(pendingConfirm.issue.loadingPath, pendingConfirm.issue)}
                  </span>
                </span>
              )}
              {pendingConfirm.issue.workshopPath && (
                <span className="l4a-path-chip">
                  <Store size={13} style={{ color: 'var(--md-sys-color-tertiary)' }} />
                  <span className="md-mono">
                    {formatSafePathLabel(
                      pendingConfirm.issue.workshopPath,
                      pendingConfirm.issue,
                    )}
                  </span>
                </span>
              )}
            </div>
          )}
          <div
            className="l4a-callout"
            data-tone={
              pendingConfirm.action === 'keep_workshop_delete_loading' ? 'error' : 'info'
            }
          >
            <Info size={15} style={{ flexShrink: 0, marginTop: 2 }} />
            <div className="md-body-small">
              <strong>{t('reconcile.consequence')}：</strong>
              {t(`reconcile.actionHelp.${pendingConfirm.action}`)}
            </div>
          </div>
        </>
      )}
    </Dialog>
  );
}

export function ReconcileBatchConfirmDialog({
  pendingBatch,
  busy,
  destructiveActions,
  onClose,
  onConfirm,
}: {
  pendingBatch: { items: ReconcileBatchItem[] } | null;
  busy: boolean;
  destructiveActions: ReadonlySet<ReconcileAction>;
  onClose: () => void;
  onConfirm: (items: ReconcileBatchItem[]) => Promise<void>;
}) {
  const { t } = useTranslation();

  const batchSummaryGroups = useMemo(() => {
    if (!pendingBatch) return [];
    const counts = new Map<ReconcileAction, number>();
    for (const item of pendingBatch.items) {
      counts.set(item.action, (counts.get(item.action) ?? 0) + 1);
    }
    return Array.from(counts.entries());
  }, [pendingBatch]);

  const batchHasDestructive = Boolean(
    pendingBatch?.items.some((item) => destructiveActions.has(item.action)),
  );

  return (
    <Dialog
      open={Boolean(pendingBatch)}
      wide
      title={t('reconcile.batchConfirmTitle')}
      icon={
        <AlertTriangle
          size={20}
          style={{
            color: batchHasDestructive
              ? 'var(--md-sys-color-error)'
              : 'var(--md-sys-color-primary)',
          }}
        />
      }
      onClose={onClose}
      actions={
        pendingBatch && (
          <>
            <Button variant="text" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button
              variant="filled"
              tone={batchHasDestructive ? 'error' : 'default'}
              disabled={busy}
              onClick={async () => {
                const items = pendingBatch.items;
                onClose();
                await onConfirm(items);
              }}
            >
              {t('common.confirm')} ({pendingBatch.items.length})
            </Button>
          </>
        )
      }
    >
      {pendingBatch && (
        <>
          <div className="md-body-medium">
            {t('reconcile.batchConfirmSummary', { count: pendingBatch.items.length })}
          </div>
          <div className="l4a-diff-table">
            {batchSummaryGroups.map(([action, count]) => (
              <div key={action} className="l4a-diff-row">
                <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
                  <span className="md-title-small">{t(`reconcile.actions.${action}`)}</span>
                  <span
                    className="md-pill"
                    data-tone={action === 'keep_workshop_delete_loading' ? 'error' : 'primary'}
                  >
                    {t('common.items', { count })}
                  </span>
                </div>
                <span
                  className="md-body-small"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  {t(`reconcile.actionHelp.${action}`)}
                </span>
              </div>
            ))}
          </div>
        </>
      )}
    </Dialog>
  );
}

export function ReconcileHelpDialog({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation();

  return (
    <Dialog
      open={open}
      wide
      title={t('reconcile.helpTitle')}
      icon={<HelpCircle size={20} style={{ color: 'var(--md-sys-color-primary)' }} />}
      onClose={onClose}
      actions={
        <Button variant="filled" onClick={onClose}>
          {t('common.close')}
        </Button>
      }
    >
      <p className="md-body-small" style={{ margin: 0, color: 'var(--md-sys-color-on-surface-variant)' }}>
        {t('reconcile.helpIntro')}
      </p>

      <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
        <span className="md-title-small">{t('reconcile.helpIssuesHeading')}</span>
        <div className="l4a-help-grid">
          {ALL_ISSUE_KINDS.map((kind) => (
            <div key={kind} className="l4a-help-item">
              <ReconcileKindPill kind={kind} style={{ alignSelf: 'flex-start' }} />
              <span className="md-body-small" style={{ color: 'var(--md-sys-color-on-surface-variant)' }}>
                {t(`reconcile.kindHelp.${kind}`)}
              </span>
            </div>
          ))}
        </div>
      </div>

      <div className="l4a-divider" />

      <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
        <span className="md-title-small">{t('reconcile.helpActionsHeading')}</span>
        <div className="l4a-help-actions-list">
          {ALL_ACTIONS.map((act) => (
            <div key={act} className="l4a-help-action-row">
              <span
                className="md-label-medium"
                style={{
                  color:
                    act === 'keep_workshop_delete_loading'
                      ? 'var(--md-sys-color-error)'
                      : 'var(--md-sys-color-on-surface)',
                }}
              >
                {t(`reconcile.actions.${act}`)}
              </span>
              <span className="md-body-small" style={{ color: 'var(--md-sys-color-on-surface-variant)' }}>
                {t(`reconcile.actionHelp.${act}`)}
              </span>
            </div>
          ))}
        </div>
      </div>
    </Dialog>
  );
}
