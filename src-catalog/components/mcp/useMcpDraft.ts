import { useRef, useState } from 'react';
import { dequal } from 'dequal';
import {
  ApiError,
  getMcpStatus,
  updateMcpConfig,
  type CatalogMcpConfigDto,
  type CatalogMcpStatus,
} from '../../api';
import { formatErrorMessage } from '../shared/errorMessage';
import { normalizeConfigForCompare } from './mcpConfigUtils';

export interface McpDraftState {
  config: CatalogMcpConfigDto;
  revision: string;
}

export function useMcpDraft(
  mcp: CatalogMcpStatus,
  onMcpUpdated: (next: CatalogMcpStatus) => void,
  onNotify: (msg: string, tone?: 'default' | 'error') => void,
) {
  const [draft, setDraft] = useState<McpDraftState | null>(null);
  const [saving, setSaving] = useState(false);
  const [refreshing, setRefreshing] = useState(false);

  const refreshSeqRef = useRef(0);
  const pendingMutationsRef = useRef(0);
  const needsStatusRefreshRef = useRef(false);
  const mutationEpochRef = useRef(0);

  const effective = draft?.config ?? mcp.config;
  const staleDraft = draft !== null && draft.revision !== mcp.configRevision;
  const dirty =
    draft !== null &&
    !dequal(normalizeConfigForCompare(draft.config), normalizeConfigForCompare(mcp.config));

  const updateDraft = (updater: (curr: CatalogMcpConfigDto) => CatalogMcpConfigDto) => {
    setDraft((prev) => ({
      config: updater(prev?.config ?? mcp.config),
      revision: prev?.revision ?? mcp.configRevision,
    }));
  };

  const discardDraft = () => setDraft(null);

  const handleRefresh = async () => {
    if (pendingMutationsRef.current > 0) {
      return;
    }
    const seq = ++refreshSeqRef.current;
    const epochAtStart = mutationEpochRef.current;
    setRefreshing(true);
    try {
      const next = await getMcpStatus();
      if (
        seq === refreshSeqRef.current &&
        pendingMutationsRef.current === 0 &&
        epochAtStart === mutationEpochRef.current
      ) {
        needsStatusRefreshRef.current = false;
        onMcpUpdated(next);
      }
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      if (seq === refreshSeqRef.current) setRefreshing(false);
    }
  };

  const handleSaveConfig = async () => {
    if (!draft || staleDraft) return;
    if (pendingMutationsRef.current > 0) {
      needsStatusRefreshRef.current = true;
    }
    pendingMutationsRef.current += 1;
    mutationEpochRef.current += 1;
    const savedDraft = draft;
    setSaving(true);
    try {
      const payload = normalizeConfigForCompare(savedDraft.config);
      const next = await updateMcpConfig(payload, savedDraft.revision);
      setDraft((curr) => {
        if (curr === savedDraft) return null;
        return curr && curr.revision === savedDraft.revision
          ? { ...curr, revision: next.configRevision }
          : curr;
      });
      if (!needsStatusRefreshRef.current) {
        onMcpUpdated(next);
      }
      onNotify(
        next.active ? 'MCP 配置已保存并立即热生效' : 'MCP 配置已保存至 catalog.toml',
      );
    } catch (err) {
      if (!(err instanceof ApiError) || err.status === 408 || err.status === 412 || err.status >= 500) {
        needsStatusRefreshRef.current = true;
      }
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      pendingMutationsRef.current -= 1;
      mutationEpochRef.current += 1;
      if (pendingMutationsRef.current === 0 && needsStatusRefreshRef.current) {
        void handleRefresh();
      }
      setSaving(false);
    }
  };

  return {
    effective,
    staleDraft,
    dirty,
    saving,
    refreshing,
    updateDraft,
    discardDraft,
    handleRefresh,
    handleSaveConfig,
  };
}
