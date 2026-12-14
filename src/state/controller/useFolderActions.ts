import { useCallback } from 'react';
import type {
  FolderDeletePolicy,
  FolderToggleReport,
  SaveFolderRequest,
} from '../../api/ipc';
import {
  runBusyAction,
  runToggleAction,
  type ToggleSummaryContext,
} from './actionHelpers';
import type { DesktopClient } from './types';

export interface UseFolderActionsParams {
  client: DesktopClient;
  ctx: ToggleSummaryContext;
}

export function useFolderActions({ client, ctx }: UseFolderActionsParams) {
  const { refresh, tRef } = ctx;

  const saveFolder = useCallback(
    (request: SaveFolderRequest, initialAddonIds?: string[]) =>
      runBusyAction(
        ctx,
        async () => {
          const folder = await client.saveFolder(request);
          if (initialAddonIds && initialAddonIds.length > 0) {
            try {
              await client.moveAddonsToFolder(initialAddonIds, folder.id);
            } catch (err) {
              await refresh();
              throw err;
            }
          }
          return folder;
        },
        null,
        () =>
          initialAddonIds && initialAddonIds.length > 0
            ? tRef.current('toast.movedToFolder', { count: initialAddonIds.length })
            : tRef.current('common.done'),
      ),
    [client, ctx, refresh, tRef],
  );

  const moveFolder = useCallback(
    (folderId: string, parentId?: string | null, sortOrder?: number | null) =>
      runBusyAction(
        ctx,
        () => client.moveFolder(folderId, parentId ?? null, sortOrder ?? null),
        null,
        (folder) => tRef.current('toast.folderMoved', { name: folder.name }),
      ),
    [client, ctx, tRef],
  );

  const deleteFolder = useCallback(
    (folderId: string, policy: FolderDeletePolicy = 'promote_children') =>
      runBusyAction(
        ctx,
        async () => {
          await client.deleteFolder(folderId, policy);
          return true;
        },
        false,
        () => tRef.current('common.done'),
      ),
    [client, ctx, tRef],
  );

  const moveAddonsToFolder = useCallback(
    async (addonIds: string[], folderId?: string | null) => {
      if (addonIds.length === 0) return true;
      return runBusyAction(
        ctx,
        async () => {
          await client.moveAddonsToFolder(addonIds, folderId ?? null);
          return true;
        },
        false,
        () =>
          folderId
            ? tRef.current('toast.movedToFolder', { count: addonIds.length })
            : tRef.current('toast.movedToUnorganized', { count: addonIds.length }),
      );
    },
    [client, ctx, tRef],
  );

  const setFolderAddons = useCallback(
    (folderId: string, addonIds: string[]) =>
      runBusyAction(
        ctx,
        () => client.setFolderAddons(folderId, addonIds),
        null,
        () => tRef.current('common.done'),
      ),
    [client, ctx, tRef],
  );

  const toggleFolder = useCallback(
    (folderId: string, enabled: boolean) =>
      runToggleAction(ctx, () => client.toggleFolder(folderId, enabled)),
    [client, ctx],
  );

  const toggleAddonsInFolder = useCallback(
    (folderId: string, addonIds: string[], enabled: boolean) =>
      runToggleAction(ctx, () => client.toggleAddonsInFolder(folderId, addonIds, enabled)),
    [client, ctx],
  );

  const rollRandomFolder = useCallback(
    (folderId: string) => runToggleAction(ctx, () => client.rollRandomFolder(folderId)),
    [client, ctx],
  );

  const rollAllRandomFolders = useCallback(
    async (folderIds: string[]) => {
      if (folderIds.length === 0) return null;
      return runToggleAction(ctx, async () => {
        let enabledCount = 0;
        let disabledCount = 0;
        let refreshError: FolderToggleReport['batch']['refreshError'];
        const skippedSet = new Set<string>();
        const selectedSet = new Set<string>();
        const items: FolderToggleReport['batch']['items'] = [];
        let mutated = false;
        try {
          for (const fid of folderIds) {
            const r = await client.rollRandomFolder(fid);
            mutated = true;
            enabledCount += r.enabledCount;
            disabledCount += r.disabledCount;
            if (!refreshError && r.batch.refreshError) refreshError = r.batch.refreshError;
            for (const s of r.skippedWorkshopOnly) skippedSet.add(s);
            for (const s of r.selectedAddonIds) selectedSet.add(s);
            items.push(...r.batch.items);
          }
        } catch (err) {
          if (mutated) await refresh();
          throw err;
        }
        return {
          folderId: folderIds[0],
          enabledCount,
          disabledCount,
          selectedAddonIds: Array.from(selectedSet),
          skippedWorkshopOnly: Array.from(skippedSet),
          batch: refreshError ? { items, refreshError } : { items },
        };
      });
    },
    [client, ctx, refresh],
  );

  const batchToggleWithRules = useCallback(
    async (
      plan: { unruledIds: string[]; ruledByFolder: ReadonlyMap<string, string[]> },
      enabled: boolean,
    ) => {
      if (plan.unruledIds.length === 0 && plan.ruledByFolder.size === 0) return null;
      return runToggleAction(ctx, async () => {
        let enabledCount = 0;
        let disabledCount = 0;
        let refreshError: FolderToggleReport['batch']['refreshError'];
        const skippedSet = new Set<string>();
        const items: FolderToggleReport['batch']['items'] = [];

        if (plan.unruledIds.length > 0) {
          const batch = await client.toggleAddons(plan.unruledIds, enabled, false);
          if (!refreshError && batch.refreshError) refreshError = batch.refreshError;
          for (const item of batch.items) {
            items.push(item);
            if (item.status === 'applied') {
              if (enabled) enabledCount += 1;
              else disabledCount += 1;
            }
          }
        }
        for (const [fid, ids] of plan.ruledByFolder.entries()) {
          const r = await client.toggleAddonsInFolder(fid, ids, enabled);
          enabledCount += r.enabledCount;
          disabledCount += r.disabledCount;
          if (!refreshError && r.batch.refreshError) refreshError = r.batch.refreshError;
          for (const s of r.skippedWorkshopOnly) skippedSet.add(s);
          items.push(...r.batch.items);
        }

        return {
          enabledCount,
          disabledCount,
          skippedWorkshopOnly: Array.from(skippedSet),
          batch: refreshError ? { items, refreshError } : { items },
        };
      });
    },
    [client, ctx],
  );

  const importCollectionToFolder = useCallback(
    (collectionId: string, parentId?: string | null) =>
      runBusyAction(
        ctx,
        () => client.importCollectionToFolder(collectionId, parentId ?? null),
        null,
        (folder) => tRef.current('toast.collectionImportedToFolder', { name: folder.name }),
      ),
    [client, ctx, tRef],
  );

  return {
    saveFolder,
    moveFolder,
    deleteFolder,
    moveAddonsToFolder,
    setFolderAddons,
    toggleFolder,
    toggleAddonsInFolder,
    rollRandomFolder,
    rollAllRandomFolders,
    batchToggleWithRules,
    importCollectionToFolder,
  };
}
