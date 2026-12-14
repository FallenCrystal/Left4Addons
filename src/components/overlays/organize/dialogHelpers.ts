import { useMemo, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import type { AddonFolder, AddonSummary, BundleRecord, FolderMode } from '../../../api/ipc';
import { buildCohesiveFolderLookup, buildFlatFolderOptions } from '../../views/organize/treeHelpers';

export const FOLDER_COLORS = [
  '#246A4D',
  '#006399',
  '#964422',
  '#6750A4',
  '#8B5E00',
  '#AD2E56',
  '#3D6373',
];

export const FOLDER_MODES: FolderMode[] = ['normal', 'single', 'single_random', 'lockstep'];

export function pickRandomFolderColor(existingFolders: readonly AddonFolder[]): string {
  const usage = new Map<string, number>();
  for (const hex of FOLDER_COLORS) usage.set(hex, 0);
  for (const f of existingFolders) {
    if (!f.parentId && f.color && usage.has(f.color)) {
      usage.set(f.color, (usage.get(f.color) ?? 0) + 1);
    }
  }
  const minCount = Math.min(...usage.values());
  const candidates = FOLDER_COLORS.filter((hex) => (usage.get(hex) ?? 0) === minCount);
  const pool = candidates.length > 0 ? candidates : FOLDER_COLORS;
  return pool[Math.floor(Math.random() * pool.length)];
}

export function submitOnEnter(canSubmit: boolean, submit: () => void) {
  return (e: ReactKeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter' && !e.nativeEvent.isComposing && canSubmit) {
      e.preventDefault();
      submit();
    }
  };
}

export interface SelectionSetController {
  selectedIds: Set<string>;
  setSelectedIds: (next: Set<string> | ((prev: Set<string>) => Set<string>)) => void;
  toggleId: (id: string) => void;
  toggleManyIds: (ids: string[]) => void;
  selectMany: (ids: string[]) => void;
  clearIds: (ids: Iterable<string>) => void;
}

export function useSelectionSet(init: () => Iterable<string>): SelectionSetController {
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set(init()));
  const toggleId = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };
  const toggleManyIds = (ids: string[]) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      const allSelected = ids.every((id) => next.has(id));
      for (const id of ids) {
        if (allSelected) next.delete(id);
        else next.add(id);
      }
      return next;
    });
  };
  const selectMany = (ids: string[]) => setSelectedIds((prev) => new Set([...prev, ...ids]));
  const clearIds = (ids: Iterable<string>) =>
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const id of ids) next.delete(id);
      return next;
    });
  return { selectedIds, setSelectedIds, toggleId, toggleManyIds, selectMany, clearIds };
}

export function useFolderLookupMaps(
  folders: readonly AddonFolder[],
  bundles: readonly BundleRecord[] | undefined,
  addons: readonly AddonSummary[],
  active: boolean,
) {
  return useMemo(() => {
    if (!active) {
      return {
        folderIdByAddonId: new Map<string, string>(),
        folderPathByFolderId: new Map<string, string>(),
      };
    }
    const addonsById = new Map(addons.map((a) => [a.id, a]));
    const flat = buildFlatFolderOptions(folders);
    const folderPathByFolderId = new Map(flat.map((o) => [o.id, o.pathLabel]));
    const { cohesiveAddonFolder } = buildCohesiveFolderLookup(folders, bundles ?? [], addonsById);
    return { folderIdByAddonId: cohesiveAddonFolder, folderPathByFolderId };
  }, [folders, bundles, addons, active]);
}
