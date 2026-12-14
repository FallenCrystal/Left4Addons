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

export function ReconcilePathChips({
  issue,
  formatSafePathLabel,
  onOpenInFileManager,
}: {
  issue: ReconcileIssue;
  formatSafePathLabel: (path: string, issue: ReconcileIssue) => string;
  onOpenInFileManager?: (path: string) => void;
}) {
  const { t } = useTranslation();
  if (!issue.loadingPath && !issue.workshopPath) return null;

  const interactive = Boolean(onOpenInFileManager);
  const iconSize = interactive ? 12 : 13;
  const entries = [
    issue.loadingPath && { path: issue.loadingPath, isWorkshop: false },
    issue.workshopPath && { path: issue.workshopPath, isWorkshop: true },
  ].filter(Boolean) as Array<{ path: string; isWorkshop: boolean }>;

  const renderChip = ({ path, isWorkshop }: { path: string; isWorkshop: boolean }) => {
    const Icon = isWorkshop ? Store : Folder;
    const iconColor = isWorkshop ? 'var(--md-sys-color-tertiary)' : 'var(--md-sys-color-primary)';
    const content = (
      <>
        <Icon size={iconSize} style={{ color: iconColor, flexShrink: 0 }} />
        <span className={interactive ? 'md-mono l4a-truncate' : 'md-mono'}>
          {formatSafePathLabel(path, issue)}
        </span>
        {interactive && <FolderOpen size={11} style={{ opacity: 0.65, flexShrink: 0 }} />}
      </>
    );

    if (onOpenInFileManager) {
      return (
        <button
          key={isWorkshop ? 'ws' : 'loading'}
          type="button"
          className="l4a-path-chip l4a-path-chip-btn"
          data-tooltip={t('common.openInExplorer')}
          onClick={() => onOpenInFileManager(path)}
        >
          {content}
        </button>
      );
    }

    return (
      <span key={isWorkshop ? 'ws' : 'loading'} className="l4a-path-chip">
        {content}
      </span>
    );
  };

  return (
    <div className="l4a-path-compare">
      {entries.length === 2 ? (
        <>
          {renderChip(entries[0])}
          {interactive && (
            <ArrowLeftRight
              size={12}
              style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
            />
          )}
          {renderChip(entries[1])}
        </>
      ) : (
        renderChip(entries[0])
      )}
    </div>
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
    <article className="l4a-reconcile-row" data-selected={selected ? 'true' : 'false'}>
      <div className="l4a-reconcile-row-main">
        <Checkbox checked={selected} label={title} onChange={() => onToggleSelect(issue.id)} />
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
            <ReconcilePathChips
              issue={issue}
              formatSafePathLabel={formatSafePathLabel}
              onOpenInFileManager={onOpenInFileManager}
            />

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
