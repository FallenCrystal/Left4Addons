import type { CSSProperties } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowLeftRight,
  Folder,
  FolderOpen,
  HelpCircle,
  Info,
  Store,
} from 'lucide-react';
import type { ReconcileAction, ReconcileIssue, ReconcileIssueKind } from '../../../api/ipc';
import { formatTimestamp } from '../../../utils/format';
import { Button, Checkbox, IconButton } from '../../m3/primitives';

function issueTone(kind: ReconcileIssueKind): 'error' | 'tertiary' | 'secondary' {
  if (kind === 'dummy_overwritten_by_game_update' || kind === 'disabled_workshop_conflict') {
    return 'error';
  }
  if (kind === 'new_workshop_auto_download' || kind === 'duplicate_identical_vpk') {
    return 'tertiary';
  }
  return 'secondary';
}

export function ReconcileKindPill({
  kind,
  style,
}: {
  kind: ReconcileIssueKind;
  style?: CSSProperties;
}) {
  const { t } = useTranslation();
  return (
    <span className="md-pill" data-tone={issueTone(kind)} style={style}>
      {t(`reconcile.kinds.${kind}`)}
    </span>
  );
}

export interface ReconcileIssueRowProps {
  issue: ReconcileIssue;
  title: string;
  selected: boolean;
  helpExpanded: boolean;
  busy: boolean;
  formatSafePathLabel: (path: string, issue: ReconcileIssue) => string;
  onToggleSelect: (id: string) => void;
  onToggleHelp: (id: string) => void;
  onActionClick: (issue: ReconcileIssue, title: string, action: ReconcileAction) => void;
  onOpenInFileManager: (path: string) => void;
}

export function ReconcileIssueRow({
  issue,
  title,
  selected,
  helpExpanded,
  busy,
  formatSafePathLabel,
  onToggleSelect,
  onToggleHelp,
  onActionClick,
  onOpenInFileManager,
}: ReconcileIssueRowProps) {
  const { t } = useTranslation();

  return (
    <article
      className="l4a-reconcile-row"
      data-selected={selected ? 'true' : 'false'}
    >
      <div className="l4a-reconcile-row-main">
        <Checkbox
          checked={selected}
          label={title}
          onChange={() => onToggleSelect(issue.id)}
        />
        <div className="l4a-reconcile-row-content">
          <div className="l4a-reconcile-row-top">
            <ReconcileKindPill kind={issue.kind} />
            <span className="md-title-small l4a-truncate">{title}</span>
            {issue.workshopId && (
              <span
                className="md-body-small md-mono"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                #{issue.workshopId}
              </span>
            )}
            <span
              className="md-body-small l4a-reconcile-time"
              style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
            >
              {formatTimestamp(issue.detectedAt)}
            </span>
          </div>

          <div className="l4a-reconcile-row-bottom">
            {(issue.loadingPath || issue.workshopPath) && (
              <div className="l4a-path-compare">
                {issue.loadingPath && (
                  <button
                    type="button"
                    className="l4a-path-chip l4a-path-chip-btn"
                    data-tooltip={t('common.openInExplorer')}
                    onClick={() => onOpenInFileManager(issue.loadingPath!)}
                  >
                    <Folder
                      size={12}
                      style={{ color: 'var(--md-sys-color-primary)', flexShrink: 0 }}
                    />
                    <span className="md-mono l4a-truncate">
                      {formatSafePathLabel(issue.loadingPath, issue)}
                    </span>
                    <FolderOpen size={11} style={{ opacity: 0.65, flexShrink: 0 }} />
                  </button>
                )}
                {issue.loadingPath && issue.workshopPath && (
                  <ArrowLeftRight
                    size={12}
                    style={{
                      color: 'var(--md-sys-color-on-surface-variant)',
                      flexShrink: 0,
                    }}
                  />
                )}
                {issue.workshopPath && (
                  <button
                    type="button"
                    className="l4a-path-chip l4a-path-chip-btn"
                    data-tooltip={t('common.openInExplorer')}
                    onClick={() => onOpenInFileManager(issue.workshopPath!)}
                  >
                    <Store
                      size={12}
                      style={{ color: 'var(--md-sys-color-tertiary)', flexShrink: 0 }}
                    />
                    <span className="md-mono l4a-truncate">
                      {formatSafePathLabel(issue.workshopPath, issue)}
                    </span>
                    <FolderOpen size={11} style={{ opacity: 0.65, flexShrink: 0 }} />
                  </button>
                )}
              </div>
            )}

            <div className="l4a-reconcile-actions">
              {issue.availableActions.map((act) => {
                const isRecommended = act === issue.recommendedAction;
                const isIgnore = act === 'ignore';
                const isDeleteLocal = act === 'keep_workshop_delete_loading';
                return (
                  <Button
                    key={act}
                    size="sm"
                    variant={isRecommended ? 'tonal' : isIgnore ? 'text' : 'outlined'}
                    tone={isDeleteLocal ? 'error' : 'default'}
                    disabled={busy}
                    title={t(`reconcile.actionHelp.${act}`)}
                    onClick={() => onActionClick(issue, title, act)}
                  >
                    {t(`reconcile.actions.${act}`)}
                  </Button>
                );
              })}
              <IconButton
                size="sm"
                active={helpExpanded}
                label={t('reconcile.explainIssue')}
                onClick={() => onToggleHelp(issue.id)}
              >
                <HelpCircle size={15} />
              </IconButton>
            </div>
          </div>
        </div>
      </div>

      {helpExpanded && (
        <div className="l4a-reconcile-explain">
          <div className="l4a-reconcile-explain-cause">
            <Info size={14} style={{ flexShrink: 0, marginTop: 2 }} />
            <span className="md-body-small">{t(`reconcile.kindHelp.${issue.kind}`)}</span>
          </div>
          <ul className="l4a-reconcile-explain-list">
            {issue.availableActions.map((act) => (
              <li key={act} className="md-body-small">
                <strong>{t(`reconcile.actions.${act}`)}</strong>
                {act === issue.recommendedAction && (
                  <span className="md-pill" data-tone="primary" style={{ marginLeft: 6, height: 18 }}>
                    {t('reconcile.recommended')}
                  </span>
                )}
                <span>：{t(`reconcile.actionHelp.${act}`)}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </article>
  );
}
