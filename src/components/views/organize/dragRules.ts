import type { AddonFolder } from '../../../api/ipc';
import { collectDescendantFolderIds } from './treeHelpers';

export type OrganizeDragSource =
  | {
      kind: 'addons';
      addonIds: string[];
      label: string;
      count: number;
      isBundle?: boolean;
    }
  | {
      kind: 'folder';
      folderId: string;
      label: string;
      parentId: string | null;
    };

export type OrganizeDropKind = 'folder' | 'unorganized' | 'root';

export interface ActiveDropZone {
  zoneKey: string;
  kind: OrganizeDropKind;
  folderId: string | null;
  label: string;
  valid: boolean;
}

export interface OrganizeHoverResult {
  zone: ActiveDropZone | null;
  autoExpandId: string | null;
}

export function evaluateOrganizeDrop(
  source: OrganizeDragSource,
  kind: OrganizeDropKind,
  targetFolderId: string | null,
  folders: readonly AddonFolder[],
): { applicable: boolean; valid: boolean } {
  if (source.kind === 'addons') {
    if (source.addonIds.length === 0 || kind === 'root') {
      return { applicable: false, valid: false };
    }
    if (kind === 'unorganized') {
      const hasAnyOrganized = folders.some((f) =>
        source.addonIds.some((id) => f.addonIds.includes(id)),
      );
      return { applicable: hasAnyOrganized, valid: hasAnyOrganized };
    }
    if (!targetFolderId) {
      return { applicable: false, valid: false };
    }
    const target = folders.find((f) => f.id === targetFolderId);
    if (!target) {
      return { applicable: false, valid: false };
    }
    const alreadyAllInTarget = source.addonIds.every((id) => target.addonIds.includes(id));
    return alreadyAllInTarget
      ? { applicable: false, valid: false }
      : { applicable: true, valid: true };
  }

  if (kind === 'unorganized') {
    return { applicable: false, valid: false };
  }
  if (kind === 'root') {
    const canPromoteToRoot = source.parentId !== null;
    return { applicable: canPromoteToRoot, valid: canPromoteToRoot };
  }
  if (!targetFolderId || targetFolderId === source.folderId || targetFolderId === source.parentId) {
    return { applicable: false, valid: false };
  }
  if (!folders.some((f) => f.id === targetFolderId)) {
    return { applicable: false, valid: false };
  }
  if (collectDescendantFolderIds(source.folderId, folders).has(targetFolderId)) {
    return { applicable: true, valid: false };
  }
  return { applicable: true, valid: true };
}

export function resolveOrganizeDropTarget(
  clientX: number,
  clientY: number,
  fallbackTarget: EventTarget | null,
  source: OrganizeDragSource,
  folders: readonly AddonFolder[],
): OrganizeHoverResult {
  if (
    typeof window !== 'undefined' &&
    window.innerWidth > 0 &&
    window.innerHeight > 0 &&
    (clientX < 0 ||
      clientY < 0 ||
      clientX > window.innerWidth ||
      clientY > window.innerHeight)
  ) {
    return { zone: null, autoExpandId: null };
  }

  const hitEl =
    typeof document !== 'undefined' && typeof document.elementFromPoint === 'function'
      ? document.elementFromPoint(clientX, clientY)
      : null;
  let zoneEl: Element | null = hitEl
    ? (hitEl.closest?.('[data-organize-drop-zone]') ?? null)
    : fallbackTarget instanceof Element
      ? (fallbackTarget.closest?.('[data-organize-drop-zone]') ?? null)
      : null;

  let candidateAutoExpandId: string | null = null;
  while (zoneEl) {
    const zoneKey = zoneEl.getAttribute('data-organize-drop-zone') ?? '';
    const kind = (zoneEl.getAttribute('data-organize-drop-kind') ?? 'folder') as OrganizeDropKind;
    const folderId = zoneEl.getAttribute('data-organize-drop-folder-id') || null;
    const label = zoneEl.getAttribute('data-organize-drop-label') ?? '';
    const autoExpand = zoneEl.getAttribute('data-organize-auto-expand') === 'true';

    if (!candidateAutoExpandId && autoExpand && folderId) {
      const blockedDescendant =
        source.kind === 'folder' &&
        collectDescendantFolderIds(source.folderId, folders).has(folderId);
      if (!blockedDescendant) {
        candidateAutoExpandId = folderId;
      }
    }

    const verdict = evaluateOrganizeDrop(source, kind, folderId, folders);
    if (verdict.applicable) {
      return {
        zone: {
          zoneKey,
          kind,
          folderId,
          label,
          valid: verdict.valid,
        },
        autoExpandId: verdict.valid ? candidateAutoExpandId : null,
      };
    }
    zoneEl = zoneEl.parentElement?.closest?.('[data-organize-drop-zone]') ?? null;
  }
  return { zone: null, autoExpandId: candidateAutoExpandId };
}
