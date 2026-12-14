import type { CSSProperties, MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, ChevronRight, Dices } from 'lucide-react';
import type { AddonNamePreference, AddonSummary } from '../../../api/ipc';
import {
  useContentFilterContext,
  type ContentFilterContextValue,
} from '../../../state/ContentFilterContext';
import {
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { IconButton, Radio, Switch } from '../../m3/primitives';
import { resolveBundleCardState } from './helpers';
import { FolderModeIcon } from './OrganizeShared';
import type { ActiveSingleUnit, FolderTreeNode, OrganizeSelection } from './treeHelpers';
import type { useOrganizeDragDrop } from './useOrganizeDragDrop';

function formatActiveSingleUnitName(
  unit: ActiveSingleUnit | null,
  addonsById: ReadonlyMap<string, AddonSummary>,
  namePreference: AddonNamePreference,
  filterCtx: ContentFilterContextValue,
  t: ReturnType<typeof useTranslation>['t'],
): string | null {
  if (!unit) return null;
  if (unit.kind === 'subfolder') return unit.node.folder.name;
  if (unit.kind === 'addon') {
    const cardFilter = resolveLibraryAddonCardFilter(unit.addon, filterCtx);
    return cardFilter.blurWholeCard
      ? formatRedactedAddonLabel(unit.addon.workshopId, t, cardFilter.failureDisplay)
      : formatFilteredAddonTitle(unit.addon, namePreference, filterCtx, t);
  }
  const allKnown = unit.bundle.memberAddonIds
    .map((id) => addonsById.get(id))
    .filter((a): a is AddonSummary => Boolean(a));
  const visibleMembers = unit.members.filter(
    (m) => !resolveLibraryAddonCardFilter(m, filterCtx).hiddenCard,
  );
  return resolveBundleCardState(unit.bundle, visibleMembers, allKnown, filterCtx, t).displayName;
}

function resolveFolderStatus(
  node: FolderTreeNode,
  forSubtitle: boolean,
  addonsById: ReadonlyMap<string, AddonSummary>,
  namePreference: AddonNamePreference,
  filterCtx: ContentFilterContextValue,
  t: ReturnType<typeof useTranslation>['t'],
): {
  tone: 'surface' | 'secondary' | 'primary' | 'tertiary' | 'error';
  text: string;
  isConflict?: boolean;
} {
  const isSingle = node.folder.mode === 'single' || node.folder.mode === 'single_random';
  if (node.subtreeLoading.length === 0) {
    return node.subtreeInstalledCount > 0 || node.subtreeAddonIds.length > 0
      ? { tone: 'secondary', text: t('organize.statusWorkshop') }
      : { tone: 'surface', text: t('organize.statusEmpty') };
  }
  if (isSingle) {
    if (node.activeLogicalUnits > 1) {
      return {
        tone: 'error',
        text: t('organize.singleConflictPill', { count: node.activeLogicalUnits }),
        isConflict: true,
      };
    }
    if (node.activeLogicalUnits === 1) {
      const activeName = forSubtitle
        ? formatActiveSingleUnitName(node.activeSingleUnit, addonsById, namePreference, filterCtx, t)
        : null;
      return {
        tone: 'primary',
        text: activeName
          ? t('organize.singleActiveTarget', { name: activeName })
          : t('organize.singleActivePill'),
      };
    }
    return { tone: 'surface', text: t('organize.singleNoneActive') };
  }
  if (node.subtreeEnabledLoading.length === 0) {
    return { tone: 'surface', text: t('organize.statusDisabled') };
  }
  if (node.subtreeEnabledLoading.length === node.subtreeLoading.length) {
    return { tone: 'primary', text: t('organize.statusEnabled') };
  }
  if (!node.canEnableMore && !node.hasSubtreeConflict) {
    return {
      tone: 'primary',
      text: t('organize.statusActiveCount', { count: node.subtreeEnabledLoading.length }),
    };
  }
  return {
    tone: 'tertiary',
    text: t('organize.statusPartial', {
      enabled: node.subtreeEnabledLoading.length,
      total: node.subtreeLoading.length,
    }),
  };
}

export function FolderStatusPill({
  node,
  addonsById,
  namePreference,
}: {
  node: FolderTreeNode;
  addonsById: ReadonlyMap<string, AddonSummary>;
  namePreference: AddonNamePreference;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const status = resolveFolderStatus(node, false, addonsById, namePreference, filterCtx, t);
  return (
    <span className="md-pill" data-tone={status.tone}>
      {status.isConflict && <AlertTriangle size={11} />}
      {status.text}
    </span>
  );
}

export function SubfolderTileGrid({
  subfolders,
  addonsById,
  namePreference,
  isParentSingle,
  hasSingleConflict,
  busy,
  dnd,
  onSelect,
  onToggleFolder,
  onRollFolder,
  onFolderContextMenu,
}: {
  subfolders: FolderTreeNode[];
  addonsById: ReadonlyMap<string, AddonSummary>;
  namePreference: AddonNamePreference;
  isParentSingle: boolean;
  hasSingleConflict: boolean;
  busy: boolean;
  dnd: ReturnType<typeof useOrganizeDragDrop>;
  onSelect: (next: OrganizeSelection) => void;
  onToggleFolder: (folderId: string, enabled: boolean) => void;
  onRollFolder: (folderId: string) => void;
  onFolderContextMenu: (e: ReactMouseEvent, node: FolderTreeNode) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  if (subfolders.length === 0) return null;

  return (
    <section className="l4a-organize-section">
      <div className="l4a-section-heading">
        <span className="md-label-medium">{t('organize.subfolders')}</span>
      </div>
      <div className="l4a-folder-grid">
        {subfolders.map((childNode) => {
          const { folder } = childNode;
          const isBeingDragged = dnd.draggingFolderId === folder.id;
          const showRadioOnTile = isParentSingle && childNode.subtreeLoading.length > 0;
          const showLockstepSwitchOnTile =
            !isParentSingle &&
            folder.mode === 'lockstep' &&
            childNode.subtreeLoading.length > 0;
          const showRollOnTile =
            !isParentSingle &&
            folder.mode === 'single_random' &&
            childNode.subtreeLoading.length > 0;
          const hasTrailingControls =
            showRollOnTile || showRadioOnTile || showLockstepSwitchOnTile;
          const showChevron = !showRadioOnTile && !showLockstepSwitchOnTile;
          const childLockstepChecked =
            childNode.subtreeLoading.length > 0 &&
            childNode.subtreeEnabledLoading.length === childNode.subtreeLoading.length;
          const tileStyle = {
            '--folder-accent': folder.color || undefined,
          } as CSSProperties;

          const status = resolveFolderStatus(
            childNode,
            true,
            addonsById,
            namePreference,
            filterCtx,
            t,
          );
          const baseParts: string[] = [
            t('common.items', { count: childNode.recursiveItemCount }),
          ];
          if (folder.mode === 'normal' && childNode.children.length > 0) {
            baseParts.push(t('organize.subfolderCount', { count: childNode.children.length }));
          } else if (folder.mode === 'lockstep') {
            baseParts.push(t('organize.folderModes.lockstep'));
          }
          if (!status.isConflict) baseParts.push(status.text);

          return (
            <article
              key={folder.id}
              className="l4a-folder-tile l4a-draggable-item"
              style={tileStyle}
              data-dragging={isBeingDragged ? 'true' : 'false'}
              data-radio-active={
                showRadioOnTile && childNode.hasAnyEnabled ? 'true' : 'false'
              }
              {...dnd.getDropZoneAttrs({
                zoneKey: `tile:${folder.id}`,
                kind: 'folder',
                folderId: folder.id,
                label: folder.name,
              })}
              onContextMenu={(e) => onFolderContextMenu(e, childNode)}
              onClick={(e) => {
                if (
                  e.target instanceof Element &&
                  e.target.closest('button, [role="radio"], [role="switch"]')
                ) {
                  return;
                }
                onSelect({ kind: 'folder', id: folder.id });
              }}
              onPointerDown={(e) =>
                dnd.startPointerDrag(e, {
                  kind: 'folder',
                  folderId: folder.id,
                  label: folder.name,
                  parentId: folder.parentId ?? null,
                })
              }
            >
              <button
                type="button"
                className="l4a-folder-tile-trigger"
                onClick={() => onSelect({ kind: 'folder', id: folder.id })}
              >
                <span className="l4a-folder-tile-icon" aria-hidden="true">
                  <FolderModeIcon mode={folder.mode} size={18} />
                </span>
                <div className="l4a-folder-tile-body">
                  <span className="md-title-small l4a-truncate">{folder.name}</span>
                  <div className="l4a-folder-tile-meta">
                    <span className="l4a-truncate">{baseParts.join(' · ')}</span>
                    {status.isConflict && (
                      <>
                        <span>·</span>
                        <span
                          style={{
                            color: 'var(--md-sys-color-error)',
                            fontWeight: 600,
                            flexShrink: 0,
                          }}
                        >
                          {status.text}
                        </span>
                      </>
                    )}
                  </div>
                </div>
                {showChevron && (
                  <span className="l4a-folder-tile-chevron" aria-hidden="true">
                    <ChevronRight size={16} />
                  </span>
                )}
              </button>

              {hasTrailingControls && (
                <div
                  className="l4a-folder-tile-trailing"
                  onClick={(e) => e.stopPropagation()}
                >
                  {showRollOnTile && (
                    <IconButton
                      size="sm"
                      variant="tonal"
                      label={t('organize.rollRandom')}
                      disabled={busy}
                      onClick={() => onRollFolder(folder.id)}
                    >
                      <Dices size={14} />
                    </IconButton>
                  )}
                  {showRadioOnTile && (
                    <Radio
                      checked={childNode.hasAnyEnabled}
                      disabled={busy}
                      label={folder.name}
                      tooltip={
                        hasSingleConflict || !childNode.hasAnyEnabled
                          ? t('organize.singleClickToSelect')
                          : t('organize.singleClickToDisable')
                      }
                      onSelect={() =>
                        onToggleFolder(
                          folder.id,
                          hasSingleConflict ? true : !childNode.hasAnyEnabled,
                        )
                      }
                    />
                  )}
                  {showLockstepSwitchOnTile && (
                    <Switch
                      compact
                      checked={childLockstepChecked}
                      disabled={busy}
                      label={folder.name}
                      onChange={(next) => onToggleFolder(folder.id, next)}
                    />
                  )}
                </div>
              )}
            </article>
          );
        })}
      </div>
    </section>
  );
}
