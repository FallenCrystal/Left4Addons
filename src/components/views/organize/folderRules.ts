import type { AddonFolder, BundleRecord } from '../../../api/ipc';

/**
 * Resolves the rule-enforcing folder ID for an addon:
 * - If the addon's direct folder is `single` or `single_random`, returns `directFolder.id`.
 * - If any ancestor is `single` or `single_random`, returns `directFolder.id`
 *   (backend/previewStore propagates any outer `lockstep` ancestor while pinning the `single` branch).
 * - Otherwise if `directFolder` or any ancestor is `lockstep`, returns the outermost `lockstep` folder ID.
 */
export function findRuleEnforcingFolderId(
  addonId: string,
  folders: readonly AddonFolder[],
  addonToFolderOverride?: ReadonlyMap<string, string>,
): string | null {
  const folderById = new Map<string, AddonFolder>();
  let directFolder: AddonFolder | null = null;
  const overrideFid = addonToFolderOverride?.get(addonId);
  for (const f of folders) {
    folderById.set(f.id, f);
    if (!directFolder && (overrideFid ? f.id === overrideFid : f.addonIds.includes(addonId))) {
      directFolder = f;
    }
  }
  if (!directFolder) return null;
  if (directFolder.mode === 'single' || directFolder.mode === 'single_random') {
    return directFolder.id;
  }

  let outermostLockstepId: string | null =
    directFolder.mode === 'lockstep' ? directFolder.id : null;
  let hasSingleAncestor = false;
  let curr: string | null | undefined = directFolder.parentId;
  const seen = new Set<string>([directFolder.id]);
  while (curr && !seen.has(curr)) {
    seen.add(curr);
    const parent = folderById.get(curr);
    if (!parent) break;
    if (parent.mode === 'lockstep') {
      outermostLockstepId = parent.id;
    } else if (parent.mode === 'single' || parent.mode === 'single_random') {
      hasSingleAncestor = true;
    }
    curr = parent.parentId;
  }

  if (hasSingleAncestor) return directFolder.id;
  return outermostLockstepId;
}

function groupBatchLogicalUnits(
  addonIds: readonly string[],
  bundles: readonly BundleRecord[],
): Array<{ repId: string; ids: string[] }> {
  const idSet = new Set(addonIds);
  const claimed = new Set<string>();
  const units: Array<{ repId: string; ids: string[] }> = [];
  for (const b of bundles) {
    if (b.memberAddonIds.length < 2) continue;
    const matched = b.memberAddonIds.filter((id) => idSet.has(id) && !claimed.has(id));
    if (matched.length > 0) {
      for (const m of matched) claimed.add(m);
      units.push({ repId: matched[0], ids: matched });
    }
  }
  for (const id of addonIds) {
    if (!claimed.has(id)) {
      claimed.add(id);
      units.push({ repId: id, ids: [id] });
    }
  }
  return units;
}

function collectSingleFolderChoices(
  repId: string,
  directFid: string,
  folderById: ReadonlyMap<string, AddonFolder>,
): Array<[string, string]> {
  const choices: Array<[string, string]> = [];
  const direct = folderById.get(directFid);
  if (!direct) return choices;
  if (direct.mode === 'single' || direct.mode === 'single_random') {
    choices.push([direct.id, `unit:${repId}`]);
  }
  let childId = direct.id;
  let parentId = direct.parentId;
  const seen = new Set<string>([direct.id]);
  while (parentId && !seen.has(parentId)) {
    seen.add(parentId);
    const parent = folderById.get(parentId);
    if (!parent) break;
    if (parent.mode === 'single' || parent.mode === 'single_random') {
      choices.push([parent.id, `sub:${childId}`]);
    }
    childId = parent.id;
    parentId = parent.parentId;
  }
  return choices;
}

export function hasSingleFolderBatchConflict(
  addonIds: readonly string[],
  folders: readonly AddonFolder[],
  bundles: readonly BundleRecord[],
  cohesiveAddonFolder?: ReadonlyMap<string, string>,
): boolean {
  if (addonIds.length < 2) return false;
  const folderById = new Map(folders.map((f) => [f.id, f]));
  const units = groupBatchLogicalUnits(addonIds, bundles);
  const claimed = new Map<string, string>();
  for (const unit of units) {
    const directFid =
      cohesiveAddonFolder?.get(unit.repId) ??
      folders.find((f) => f.addonIds.includes(unit.repId))?.id;
    if (!directFid) continue;
    for (const [singleFid, choiceKey] of collectSingleFolderChoices(
      unit.repId,
      directFid,
      folderById,
    )) {
      const prev = claimed.get(singleFid);
      if (prev !== undefined && prev !== choiceKey) return true;
      claimed.set(singleFid, choiceKey);
    }
  }
  return false;
}

export function partitionBatchToggleTargets(
  addonIds: readonly string[],
  folders: readonly AddonFolder[],
  bundles: readonly BundleRecord[],
  cohesiveAddonFolder: ReadonlyMap<string, string>,
  enabled: boolean,
): { unruledIds: string[]; ruledByFolder: Map<string, string[]> } {
  const unruledIds: string[] = [];
  const ruledByFolder = new Map<string, string[]>();
  if (addonIds.length === 0) return { unruledIds, ruledByFolder };

  const folderById = new Map(folders.map((f) => [f.id, f]));
  const units = groupBatchLogicalUnits(addonIds, bundles);
  const claimedSingleChoices = new Map<string, string>();

  for (const unit of units) {
    const ruleFid = findRuleEnforcingFolderId(unit.repId, folders, cohesiveAddonFolder);
    if (!ruleFid) {
      unruledIds.push(...unit.ids);
      continue;
    }
    if (enabled) {
      const directFid =
        cohesiveAddonFolder.get(unit.repId) ??
        folders.find((f) => f.addonIds.includes(unit.repId))?.id;
      if (directFid) {
        const choices = collectSingleFolderChoices(unit.repId, directFid, folderById);
        const conflicts = choices.some(([singleFid, choiceKey]) => {
          const prev = claimedSingleChoices.get(singleFid);
          return prev !== undefined && prev !== choiceKey;
        });
        if (conflicts) continue;
        for (const [singleFid, choiceKey] of choices) {
          claimedSingleChoices.set(singleFid, choiceKey);
        }
      }
    }
    const list = ruledByFolder.get(ruleFid) ?? [];
    list.push(...unit.ids);
    ruledByFolder.set(ruleFid, list);
  }

  return { unruledIds, ruledByFolder };
}
