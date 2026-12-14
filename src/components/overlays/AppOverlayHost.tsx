import { useMemo } from 'react';
import { dequal } from 'dequal';
import type { AddonFolder, AddonSummary, BundleRecord } from '../../api/ipc';
import type { AppController } from '../../state/useAppController';
import type { AppOverlaysState } from '../../state/useAppOverlays';
import { summarizeBatchReport } from '../../utils/format';
import {
  findRuleEnforcingFolderId,
  getFolderPathString,
  type FolderBadgeInfo,
} from '../views/organize/treeHelpers';
import { AddonDetailSheet } from './AddonDetailSheet';
import { BatchReportDialog } from './BatchReportDialog';
import { DeleteDialog } from './DeleteDialog';
import {
  DeleteFolderDialog,
  ExternalLinkDialog,
  FolderDialog,
  ManageFolderMembersDialog,
  ManualBundleDialog,
  MoveToFolderDialog,
  ProfileDialog,
  TrackCollectionDialog,
  WorkshopToggleDialog,
} from './OrganizeDialogs';
import { BatchRenameDialog, SingleRenameDialog } from './RenameDialog';
import { TaskCenterSheet } from './TaskCenterSheet';

export interface AppOverlayHostProps {
  ctrl: AppController;
  overlays: AppOverlaysState;
  addons: AddonSummary[];
  addonsById: Map<string, AddonSummary>;
  bundles: BundleRecord[];
  folders: AddonFolder[];
  cohesiveAddonFolder: ReadonlyMap<string, string>;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onMoveSingle: (addon: AddonSummary) => void;
  onSyncAndNotify: () => void;
  onFilterByContentTag: (tag: string) => void;
  onSaveLoadOrder: (addonIds: string[]) => Promise<boolean>;
  onOpenLoadPriority: () => void;
  onOpenInFileManager: (path: string) => void;
  onCopy: (text: string) => void;
}

export function AppOverlayHost({
  ctrl,
  overlays,
  addons,
  addonsById,
  bundles,
  folders,
  cohesiveAddonFolder,
  onToggleSingle,
  onMoveSingle,
  onSyncAndNotify,
  onFilterByContentTag,
  onSaveLoadOrder,
  onOpenLoadPriority,
  onOpenInFileManager,
  onCopy,
}: AppOverlayHostProps) {
  const namePreference = ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title';
  const useIdiomaticWeaponNames = ctrl.snapshot?.config.useIdiomaticWeaponNames ?? true;

  const activeDetailAddon = overlays.detailAddonId
    ? (addonsById.get(overlays.detailAddonId) ?? null)
    : null;

  const activeDetailFolderBadge = useMemo<FolderBadgeInfo | null>(() => {
    if (!activeDetailAddon) return null;
    const fid = cohesiveAddonFolder.get(activeDetailAddon.id);
    const found = fid ? folders.find((f) => f.id === fid) : null;
    if (!found) return null;
    return {
      id: found.id,
      name: found.name,
      color: found.color,
      mode: found.mode,
      pathLabel: getFolderPathString(found.id, folders) ?? found.name,
    };
  }, [activeDetailAddon, cohesiveAddonFolder, folders]);

  return (
    <>
      <AddonDetailSheet
        addon={activeDetailAddon}
        addons={addons}
        liveDownloads={ctrl.liveDownloads}
        namePreference={namePreference}
        useIdiomaticWeaponNames={useIdiomaticWeaponNames}
        bundles={bundles}
        folders={folders}
        folderBadge={activeDetailFolderBadge}
        loadPriority={ctrl.snapshot?.loadPriority}
        busy={ctrl.busy}
        onClose={() => overlays.setDetailAddonId(null)}
        onToggle={onToggleSingle}
        onMove={onMoveSingle}
        onRename={(addon) => overlays.setSingleRenameAddon(addon)}
        onDelete={(addon) => overlays.setDeleteTargets([addon])}
        onDownload={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
        onUpdate={(wid, title) => void ctrl.updateWorkshopItem(wid, title)}
        onCheckDependencies={ctrl.checkWorkshopDependencies}
        onSelectAddon={(addon) => overlays.setDetailAddonId(addon.id)}
        onSelectContentTag={onFilterByContentTag}
        onMoveToFolder={(addon) => overlays.setMoveToFolderIds([addon.id])}
        onRemoveFromFolder={(addonId) => void ctrl.moveAddonsToFolder([addonId], null)}
        onSaveLoadOrder={onSaveLoadOrder}
        onOpenLoadPriority={onOpenLoadPriority}
        onOpenExternal={(url) => overlays.setExternalUrl(url)}
        onOpenInFileManager={onOpenInFileManager}
        onCopy={onCopy}
      />

      <TaskCenterSheet
        open={overlays.tasksOpen}
        tab={overlays.tasksTab}
        onTabChange={overlays.setTasksTab}
        onClose={() => overlays.setTasksOpen(false)}
        addons={addons}
        namePreference={namePreference}
        tasks={ctrl.snapshot?.tasks ?? []}
        liveDownloads={ctrl.liveDownloads}
        missingDependencyPrompts={ctrl.missingDependencyPrompts}
        syncReport={ctrl.syncReport}
        syncing={ctrl.syncing}
        busy={ctrl.busy}
        onSync={onSyncAndNotify}
        onCancelDownload={(wid) => void ctrl.cancelDownload(wid)}
        onClearTask={ctrl.clearTask}
        onClearFinishedTasks={ctrl.clearFinishedTasks}
        onDownloadItem={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
        onDownloadMissingDependencies={ctrl.downloadMissingDependencies}
        onIgnoreMissingDependencies={ctrl.ignoreMissingDependencies}
        onUpdateItem={(wid, title) => void ctrl.updateWorkshopItem(wid, title)}
        onSafeDeleteObsolete={(wid) => void ctrl.safeDeleteObsoleteDependency(wid, true, false)}
      />

      <SingleRenameDialog
        key={`single-rename:${overlays.singleRenameAddon?.id ?? 'closed'}`}
        addon={overlays.singleRenameAddon}
        namePreference={namePreference}
        busy={ctrl.busy}
        onClose={() => overlays.setSingleRenameAddon(null)}
        onConfirm={async (addonId, fileName) => {
          const report = await ctrl.applyRenames([[addonId, fileName]]);
          if (report && !summarizeBatchReport(report).hasIssue) {
            overlays.setSingleRenameAddon(null);
          }
        }}
      />

      {ctrl.snapshot && (
        <BatchRenameDialog
          key={`batch-rename:${overlays.batchRenameIds ? overlays.batchRenameIds.join(',') : 'closed'}`}
          open={overlays.batchRenameIds !== null}
          addonIds={overlays.batchRenameIds ?? []}
          initialRules={ctrl.snapshot.config.renameRules}
          hostOs={ctrl.snapshot.hostOs}
          busy={ctrl.busy}
          onPreview={ctrl.previewRename}
          onClose={() => overlays.setBatchRenameIds(null)}
          onConfirm={async (rules, renames) => {
            if (ctrl.snapshot && !dequal(rules, ctrl.snapshot.config.renameRules)) {
              const saved = await ctrl.saveConfig(
                { ...ctrl.snapshot.config, renameRules: rules },
                false,
              );
              if (!saved) return;
            }
            const report = await ctrl.applyRenames(renames);
            if (report && !summarizeBatchReport(report).hasIssue) {
              overlays.setBatchRenameIds(null);
            }
          }}
        />
      )}

      <DeleteDialog
        key={`delete:${overlays.deleteTargets.map((item) => item.id).join(',') || 'closed'}`}
        addons={overlays.deleteTargets}
        namePreference={namePreference}
        busy={ctrl.busy}
        onClose={() => overlays.setDeleteTargets([])}
        onConfirm={async (ids, deleteDiskFile, purgeKnownRecord) => {
          const report = await ctrl.deleteAddons(ids, deleteDiskFile, purgeKnownRecord);
          if (report) {
            const failedIds = new Set(
              report.items
                .filter((i) => i.status === 'failed' || i.status === 'not_attempted')
                .map((i) => i.addonId),
            );
            if (
              overlays.detailAddonId &&
              ids.includes(overlays.detailAddonId) &&
              purgeKnownRecord &&
              !failedIds.has(overlays.detailAddonId)
            ) {
              overlays.setDetailAddonId(null);
            }
            if (!summarizeBatchReport(report).hasIssue) {
              overlays.setDeleteTargets([]);
            } else {
              overlays.setDeleteTargets((prev) => prev.filter((item) => failedIds.has(item.id)));
            }
          }
        }}
      />

      <BatchReportDialog
        payload={ctrl.batchReport}
        addonsById={addonsById}
        namePreference={namePreference}
        onClose={() => ctrl.setBatchReport(null)}
        onRescan={ctrl.scan}
      />

      <FolderDialog
        key={`folder:${overlays.folderDialogState.open ? (overlays.folderDialogState.initial?.id ?? `new-${overlays.folderDialogState.defaultParentId ?? 'root'}-${overlays.folderDialogState.preselectedAddonIds?.join(',') ?? ''}`) : 'closed'}`}
        open={overlays.folderDialogState.open}
        initial={overlays.folderDialogState.initial}
        defaultParentId={overlays.folderDialogState.defaultParentId}
        folders={folders}
        preselectedAddonIds={overlays.folderDialogState.preselectedAddonIds}
        addons={addons}
        bundles={bundles}
        namePreference={namePreference}
        busy={ctrl.busy}
        onClose={() =>
          overlays.setFolderDialogState({ open: false, initial: null, defaultParentId: null })
        }
        onSave={async (request, initialAddonIds) => {
          const saved = await ctrl.saveFolder(request, initialAddonIds);
          if (saved) {
            overlays.setFolderDialogState({ open: false, initial: null, defaultParentId: null });
          }
        }}
      />

      <ManageFolderMembersDialog
        key={`folder-members:${overlays.manageMembersFolder?.id ?? 'closed'}`}
        folder={
          overlays.manageMembersFolder
            ? (folders.find((f) => f.id === overlays.manageMembersFolder!.id) ??
              overlays.manageMembersFolder)
            : null
        }
        folders={folders}
        addons={addons}
        bundles={bundles}
        namePreference={namePreference}
        busy={ctrl.busy}
        onClose={() => overlays.setManageMembersFolder(null)}
        onSave={async (folderId, addonIds) => {
          const updated = await ctrl.setFolderAddons(folderId, addonIds);
          if (updated) overlays.setManageMembersFolder(null);
        }}
      />

      <DeleteFolderDialog
        key={`delete-folder:${overlays.deleteFolderTarget?.id ?? 'closed'}`}
        folder={overlays.deleteFolderTarget}
        hasSubfolders={
          overlays.deleteFolderTarget
            ? folders.some((f) => f.parentId === overlays.deleteFolderTarget!.id)
            : false
        }
        hasAddons={Boolean(
          overlays.deleteFolderTarget && overlays.deleteFolderTarget.addonIds.length > 0,
        )}
        busy={ctrl.busy}
        onClose={() => overlays.setDeleteFolderTarget(null)}
        onConfirm={async (folderId, policy) => {
          const ok = await ctrl.deleteFolder(folderId, policy);
          if (ok) overlays.setDeleteFolderTarget(null);
        }}
      />

      <ManualBundleDialog
        key={`manual-bundle:${overlays.bundleDialogIds ? overlays.bundleDialogIds.join(',') || 'new' : 'closed'}`}
        open={overlays.bundleDialogIds !== null}
        preselectedIds={overlays.bundleDialogIds ?? undefined}
        addons={addons}
        namePreference={namePreference}
        busy={ctrl.busy}
        onClose={() => overlays.setBundleDialogIds(null)}
        onCreate={async (name, memberIds) => {
          const ok = await ctrl.createManualBundle(name, memberIds);
          if (ok) overlays.setBundleDialogIds(null);
        }}
      />

      <TrackCollectionDialog
        key={`track-collection:${overlays.trackDialogOpen ? 'open' : 'closed'}`}
        open={overlays.trackDialogOpen}
        busy={ctrl.busy}
        onClose={() => overlays.setTrackDialogOpen(false)}
        onTrack={async (collectionId, autoSync) => {
          const record = await ctrl.trackCollection(collectionId, autoSync);
          if (record) overlays.setTrackDialogOpen(false);
        }}
      />

      <ProfileDialog
        key={`profile:${overlays.profileDialogState.open ? (overlays.profileDialogState.initial?.id ?? 'new') : 'closed'}`}
        open={overlays.profileDialogState.open}
        initial={overlays.profileDialogState.initial}
        addons={addons}
        bundles={bundles}
        folders={folders}
        namePreference={namePreference}
        busy={ctrl.busy}
        onClose={() => overlays.setProfileDialogState({ open: false, initial: null })}
        onSave={async (profile) => {
          const ok = await ctrl.saveProfile(profile);
          if (ok) overlays.setProfileDialogState({ open: false, initial: null });
        }}
      />

      <MoveToFolderDialog
        addonIds={overlays.moveToFolderIds}
        folders={folders}
        addons={addons}
        bundles={bundles}
        busy={ctrl.busy}
        onClose={() => overlays.setMoveToFolderIds([])}
        onCreateNewFolder={(ids) => {
          overlays.setMoveToFolderIds([]);
          overlays.setFolderDialogState({
            open: true,
            initial: null,
            defaultParentId: null,
            preselectedAddonIds: ids,
          });
        }}
        onMove={async (ids, targetFolderId) => {
          const ok = await ctrl.moveAddonsToFolder(ids, targetFolderId);
          if (ok) overlays.setMoveToFolderIds([]);
        }}
      />

      <WorkshopToggleDialog
        target={overlays.workshopToggleTarget}
        namePreference={namePreference}
        busy={ctrl.busy}
        onClose={() => overlays.setWorkshopToggleTarget(null)}
        onMoveThenToggle={async (addon, enabled) => {
          overlays.setWorkshopToggleTarget(null);
          const moved = await ctrl.moveAddons([addon.id], 'loading');
          const moveEntry = moved?.items.find((i) => i.addonId === addon.id);
          if (moveEntry && (moveEntry.status === 'applied' || moveEntry.status === 'unchanged')) {
            const ruleFolderId = findRuleEnforcingFolderId(addon.id, folders, cohesiveAddonFolder);
            if (ruleFolderId) {
              await ctrl.toggleAddonsInFolder(ruleFolderId, [addon.id], enabled);
            } else {
              await ctrl.toggleAddons([addon.id], enabled, false);
            }
          }
        }}
        onToggleDirectly={async (addon, enabled) => {
          overlays.setWorkshopToggleTarget(null);
          await ctrl.toggleAddons([addon.id], enabled, true);
        }}
      />

      <ExternalLinkDialog
        key={`ext-link:${overlays.externalUrl ?? 'closed'}`}
        url={overlays.externalUrl}
        onOpen={ctrl.openExternalUrl}
        onClose={() => overlays.setExternalUrl(null)}
      />
    </>
  );
}
