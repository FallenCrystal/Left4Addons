import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  CheckCircle2,
  HelpCircle,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  X,
} from 'lucide-react';
import type {
  AddonSummary,
  AppConfig,
  ReconcileAction,
  ReconcileBatchItem,
  ReconcileBatchReport,
  ReconcileIssue,
  ReconcileIssueKind,
} from '../../api/ipc';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import {
  formatFilteredAddonTitle,
  getAddonSearchRedaction,
} from '../../utils/contentFilter';
import { getFileBaseName } from '../../utils/format';
import { Button, Checkbox, EmptyState, FilterChip, IconButton } from '../m3/primitives';
import {
  ReconcileBatchConfirmDialog,
  ReconcileConfirmDialog,
  ReconcileHelpDialog,
  type PendingConfirmTarget,
} from './reconcile/ReconcileDialogs';
import { ReconcileIssueRow } from './reconcile/ReconcileIssueRow';

export interface ReconcileViewProps {
  issues: ReconcileIssue[];
  addons: AddonSummary[];
  config: AppConfig;
  busy: boolean;
  scanning: boolean;
  onScan: () => void;
  onResolve: (issueId: string, action: ReconcileAction) => Promise<void>;
  onResolveBatch: (items: ReconcileBatchItem[]) => Promise<ReconcileBatchReport | null>;
  onOpenInFileManager: (path: string) => void;
  onOpenBypassSettings: () => void;
}

const DESTRUCTIVE_ACTIONS = new Set<ReconcileAction>([
  'keep_workshop_delete_loading',
  'adopt_workshop_update',
  'keep_local_and_regenerate_dummy',
  'remove_orphan_dummy',
]);

export function ReconcileView({
  issues,
  addons,
  config,
  busy,
  scanning,
  onScan,
  onResolve,
  onResolveBatch,
  onOpenInFileManager,
  onOpenBypassSettings,
}: ReconcileViewProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const [kindFilter, setKindFilter] = useState<ReconcileIssueKind | 'all'>('all');
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [expandedHelpIds, setExpandedHelpIds] = useState<Set<string>>(new Set());
  const [helpOpen, setHelpOpen] = useState(false);

  const [pendingConfirm, setPendingConfirm] = useState<PendingConfirmTarget | null>(null);
  const [pendingBatch, setPendingBatch] = useState<{
    items: ReconcileBatchItem[];
  } | null>(null);

  const addonsById = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) map.set(a.id, a);
    return map;
  }, [addons]);

  const addonsByWorkshopId = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) {
      if (a.workshopId) map.set(a.workshopId, a);
    }
    return map;
  }, [addons]);

  const resolveIssueAddon = (issue: ReconcileIssue): AddonSummary | undefined =>
    (issue.addonId ? addonsById.get(issue.addonId) : undefined) ??
    (issue.workshopId ? addonsByWorkshopId.get(issue.workshopId) : undefined);

  const formatSafePathLabel = (path: string, issue: ReconcileIssue): string => {
    const addon = resolveIssueAddon(issue);
    if (addon) {
      const redaction = getAddonSearchRedaction(addon, filterCtx);
      if (redaction.redactTitle || redaction.redactMeta) {
        const wid = issue.workshopId ?? addon.workshopId;
        return wid ? `${wid}.vpk` : t('filter.redactedTitle');
      }
    }
    return getFileBaseName(path);
  };

  const kindCounts = useMemo(() => {
    const map = new Map<ReconcileIssueKind, number>();
    for (const issue of issues) {
      map.set(issue.kind, (map.get(issue.kind) ?? 0) + 1);
    }
    return Array.from(map.entries());
  }, [issues]);

  const activeKindFilter =
    kindFilter === 'all' || kindCounts.some(([k]) => k === kindFilter) ? kindFilter : 'all';

  const visibleIssues = useMemo(
    () =>
      activeKindFilter === 'all'
        ? issues
        : issues.filter((issue) => issue.kind === activeKindFilter),
    [issues, activeKindFilter],
  );

  const existingIds = useMemo(() => new Set(issues.map((i) => i.id)), [issues]);
  const visibleSelectedIssues = useMemo(
    () => visibleIssues.filter((i) => selectedIds.has(i.id) && existingIds.has(i.id)),
    [visibleIssues, selectedIds, existingIds],
  );

  const commonActions = useMemo(() => {
    if (visibleSelectedIssues.length === 0) return [] as ReconcileAction[];
    const first = visibleSelectedIssues[0].availableActions;
    return first.filter((act) =>
      visibleSelectedIssues.every((issue) => issue.availableActions.includes(act)),
    );
  }, [visibleSelectedIssues]);

  const toggleSelect = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set<string>();
      for (const existing of prev) {
        if (existingIds.has(existing)) next.add(existing);
      }
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleAllVisible = () => {
    if (visibleSelectedIssues.length === visibleIssues.length && visibleIssues.length > 0) {
      setSelectedIds(new Set());
    } else {
      setSelectedIds(new Set(visibleIssues.map((i) => i.id)));
    }
  };

  const toggleRowHelp = (id: string) => {
    setExpandedHelpIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleActionClick = (issue: ReconcileIssue, title: string, action: ReconcileAction) => {
    if (DESTRUCTIVE_ACTIONS.has(action)) {
      setPendingConfirm({ issue, title, action });
      return;
    }
    void onResolve(issue.id, action);
  };

  const queueBatch = (items: ReconcileBatchItem[]) => {
    if (items.length === 0) return;
    setPendingBatch({ items });
  };

  return (
    <div className="l4a-view">
      <header className="l4a-view-header">
        <h1 className="md-headline-small">{t('reconcile.title')}</h1>
        {issues.length > 0 && (
          <span className="md-pill" data-tone="error">
            {issues.length}
          </span>
        )}
        <div className="l4a-spacer" />
        <FilterChip
          label={`${t('library.dummyBypass')} · ${t(`settings.policy.${config.gameUpdateDummyPolicy}`)}`}
          selected={config.enableDummyBypass}
          icon={<ShieldCheck size={14} />}
          onClick={onOpenBypassSettings}
        />
        {visibleIssues.length > 1 && (
          <Button
            variant="filled"
            size="sm"
            disabled={busy}
            icon={<Sparkles size={14} />}
            onClick={() =>
              queueBatch(
                visibleIssues.map((issue) => ({
                  issueId: issue.id,
                  action: issue.recommendedAction,
                })),
              )
            }
          >
            {t('reconcile.batchApplyRecommended', { count: visibleIssues.length })}
          </Button>
        )}
        <IconButton
          variant="outlined"
          size="sm"
          label={t('reconcile.helpTitle')}
          title={t('reconcile.helpTitle')}
          onClick={() => setHelpOpen(true)}
        >
          <HelpCircle size={17} />
        </IconButton>
        <Button
          variant="tonal"
          size="sm"
          disabled={scanning}
          icon={<RefreshCw size={14} className={scanning ? 'md-spin' : undefined} />}
          onClick={onScan}
        >
          {t('nav.scan')}
        </Button>
      </header>

      {kindCounts.length > 1 && (
        <div className="l4a-view-toolbar">
          <div className="md-chip-row">
            <FilterChip
              label={t('common.all')}
              count={issues.length}
              selected={activeKindFilter === 'all'}
              onClick={() => setKindFilter('all')}
            />
            {kindCounts.map(([kind, count]) => (
              <FilterChip
                key={kind}
                label={t(`reconcile.kinds.${kind}`)}
                count={count}
                selected={activeKindFilter === kind}
                onClick={() => setKindFilter((curr) => (curr === kind ? 'all' : kind))}
              />
            ))}
          </div>
        </div>
      )}

      {visibleSelectedIssues.length > 0 && (
        <div className="l4a-batch-bar">
          <span className="md-label-large">
            {t('common.selected', { count: visibleSelectedIssues.length })}
          </span>
          <Button variant="text" size="sm" onClick={toggleAllVisible}>
            {t('reconcile.selectAll')}
          </Button>
          <div className="l4a-spacer" />
          <Button
            variant="filled"
            size="sm"
            disabled={busy}
            icon={<Sparkles size={14} />}
            onClick={() =>
              queueBatch(
                visibleSelectedIssues.map((issue) => ({
                  issueId: issue.id,
                  action: issue.recommendedAction,
                })),
              )
            }
          >
            {t('reconcile.batchApplySelected', { count: visibleSelectedIssues.length })}
          </Button>
          {commonActions.map((act) => (
            <Button
              key={act}
              variant={act === 'ignore' ? 'text' : 'outlined'}
              tone={act === 'keep_workshop_delete_loading' ? 'error' : 'default'}
              size="sm"
              disabled={busy}
              title={t(`reconcile.actionHelp.${act}`)}
              onClick={() =>
                queueBatch(
                  visibleSelectedIssues.map((issue) => ({
                    issueId: issue.id,
                    action: act,
                  })),
                )
              }
            >
              {t(`reconcile.actions.${act}`)}
            </Button>
          ))}
          <IconButton
            size="sm"
            label={t('common.clear')}
            onClick={() => setSelectedIds(new Set())}
          >
            <X size={16} />
          </IconButton>
        </div>
      )}

      <div className="l4a-view-scroll">
        {issues.length === 0 ? (
          <EmptyState
            icon={<CheckCircle2 size={28} style={{ color: 'var(--md-sys-color-primary)' }} />}
            title={t('reconcile.clean')}
          />
        ) : (
          <div className="l4a-reconcile-list">
            <div className="l4a-reconcile-list-head">
              <Checkbox
                checked={
                  visibleIssues.length > 0 &&
                  visibleSelectedIssues.length === visibleIssues.length
                }
                label={t('reconcile.selectAll')}
                onChange={toggleAllVisible}
              />
              <span
                className="md-label-medium"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {t('common.items', { count: visibleIssues.length })}
              </span>
            </div>

            {visibleIssues.map((issue) => {
              const addon = resolveIssueAddon(issue);
              const title = addon
                ? formatFilteredAddonTitle(addon, config.addonNamePreference, filterCtx, t)
                : issue.workshopId
                  ? `#${issue.workshopId}`
                  : issue.id;

              return (
                <ReconcileIssueRow
                  key={issue.id}
                  issue={issue}
                  title={title}
                  selected={selectedIds.has(issue.id)}
                  helpExpanded={expandedHelpIds.has(issue.id)}
                  busy={busy}
                  formatSafePathLabel={formatSafePathLabel}
                  onToggleSelect={toggleSelect}
                  onToggleHelp={toggleRowHelp}
                  onActionClick={handleActionClick}
                  onOpenInFileManager={onOpenInFileManager}
                />
              );
            })}
          </div>
        )}
      </div>

      <ReconcileConfirmDialog
        pendingConfirm={pendingConfirm}
        busy={busy}
        formatSafePathLabel={formatSafePathLabel}
        onClose={() => setPendingConfirm(null)}
        onConfirm={async (target) => {
          await onResolve(target.issue.id, target.action);
        }}
      />

      <ReconcileBatchConfirmDialog
        pendingBatch={pendingBatch}
        busy={busy}
        destructiveActions={DESTRUCTIVE_ACTIONS}
        onClose={() => setPendingBatch(null)}
        onConfirm={async (items) => {
          const report = await onResolveBatch(items);
          if (report) {
            setSelectedIds(new Set());
          }
        }}
      />

      <ReconcileHelpDialog open={helpOpen} onClose={() => setHelpOpen(false)} />
    </div>
  );
}
