import { useCallback, useState } from 'react';
import type { AddonFolder, AddonSummary, LoadoutProfile } from '../api/ipc';

export interface FolderDialogState {
  open: boolean;
  initial: AddonFolder | null;
  defaultParentId?: string | null;
  preselectedAddonIds?: string[];
}

export interface ProfileDialogState {
  open: boolean;
  initial: LoadoutProfile | null;
}

export interface WorkshopToggleTarget {
  addon: AddonSummary;
  enabled: boolean;
}

export function useAppOverlays() {
  const [detailAddonId, setDetailAddonId] = useState<string | null>(null);
  const [tasksOpen, setTasksOpen] = useState(false);
  const [tasksTab, setTasksTab] = useState<'queue' | 'sync'>('queue');
  const [singleRenameAddon, setSingleRenameAddon] = useState<AddonSummary | null>(null);
  const [batchRenameIds, setBatchRenameIds] = useState<string[] | null>(null);
  const [deleteTargets, setDeleteTargets] = useState<AddonSummary[]>([]);
  const [moveToFolderIds, setMoveToFolderIds] = useState<string[]>([]);
  const [bundleDialogIds, setBundleDialogIds] = useState<string[] | null>(null);
  const [folderDialogState, setFolderDialogState] = useState<FolderDialogState>({
    open: false,
    initial: null,
    defaultParentId: null,
  });
  const [manageMembersFolder, setManageMembersFolder] = useState<AddonFolder | null>(null);
  const [deleteFolderTarget, setDeleteFolderTarget] = useState<AddonFolder | null>(null);
  const [profileDialogState, setProfileDialogState] = useState<ProfileDialogState>({
    open: false,
    initial: null,
  });
  const [trackDialogOpen, setTrackDialogOpen] = useState(false);
  const [workshopToggleTarget, setWorkshopToggleTarget] = useState<WorkshopToggleTarget | null>(
    null,
  );
  const [externalUrl, setExternalUrl] = useState<string | null>(null);

  const openTasks = useCallback((tab: 'queue' | 'sync' = 'queue') => {
    setTasksTab(tab);
    setTasksOpen(true);
  }, []);

  return {
    detailAddonId,
    setDetailAddonId,
    tasksOpen,
    setTasksOpen,
    tasksTab,
    setTasksTab,
    openTasks,
    singleRenameAddon,
    setSingleRenameAddon,
    batchRenameIds,
    setBatchRenameIds,
    deleteTargets,
    setDeleteTargets,
    moveToFolderIds,
    setMoveToFolderIds,
    bundleDialogIds,
    setBundleDialogIds,
    folderDialogState,
    setFolderDialogState,
    manageMembersFolder,
    setManageMembersFolder,
    deleteFolderTarget,
    setDeleteFolderTarget,
    profileDialogState,
    setProfileDialogState,
    trackDialogOpen,
    setTrackDialogOpen,
    workshopToggleTarget,
    setWorkshopToggleTarget,
    externalUrl,
    setExternalUrl,
  };
}

export type AppOverlaysState = ReturnType<typeof useAppOverlays>;
