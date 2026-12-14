import type { MouseEvent as ReactMouseEvent, PointerEvent as ReactPointerEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { Layers, Link2, Map as MapIcon } from 'lucide-react';
import type { AddonNamePreference, AddonSummary } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { Checkbox, Radio, Switch } from '../../m3/primitives';
import { summarizeBundle, type LibraryDisplayItem } from '../library/helpers';
import {
  resolveAddonPresentation,
  resolveBundlePresentation,
  resolveItemControlKind,
  type ItemControlKind,
} from './helpers';
import { FolderBadgeChip } from './OrganizeShared';
import type { FolderTreeIndex, FolderTreeNode, OrganizeSelection } from './treeHelpers';
import type { ItemContextMenuParams } from './useFolderExplorerState';
import type { OrganizeDragSource } from './useOrganizeDragDrop';

function formatRelativeFolderPill(
  folderNode: FolderTreeNode | null,
  selectionKind: OrganizeSelection['kind'],
  currentNode: FolderTreeNode | null,
): string | null {
  if (!folderNode) return null;
  if (selectionKind === 'all') return folderNode.pathLabel;
  if (
    selectionKind === 'folder' &&
    currentNode &&
    folderNode.folder.id !== currentNode.folder.id
  ) {
    const rel = folderNode.path.slice(currentNode.path.length).map((p) => p.name);
    return rel.length > 0 ? rel.join(' / ') : folderNode.folder.name;
  }
  return null;
}

function ItemToggleControl({
  controlKind,
  checked,
  hasConflict = false,
  busy,
  label,
  onToggle,
}: {
  controlKind: ItemControlKind;
  checked: boolean;
  hasConflict?: boolean;
  busy: boolean;
  label: string;
  onToggle: (next: boolean) => void;
}) {
  const { t } = useTranslation();
  if (controlKind === 'lockstep_linked') {
    return (
      <span
        className="md-pill"
        data-tone={checked ? 'primary' : 'surface'}
        data-tooltip={t('organize.lockstepLinked')}
      >
        <Link2 size={11} />
        {checked ? t('common.enabled') : t('common.disabled')}
      </span>
    );
  }
  if (controlKind === 'radio') {
    const nextEnabled = hasConflict ? true : !checked;
    return (
      <Radio
        checked={checked}
        disabled={busy}
        label={label}
        tooltip={
          nextEnabled ? t('organize.singleClickToSelect') : t('organize.singleClickToDisable')
        }
        onSelect={() => onToggle(nextEnabled)}
      />
    );
  }
  return <Switch compact checked={checked} disabled={busy} label={label} onChange={onToggle} />;
}

export function ExplorerItemCard({
  item,
  layout,
  selectionKind,
  currentNode,
  tree,
  namePreference,
  busy,
  showBatchBar,
  batchMode,
  validSelectedIds,
  draggingAddonIdSet,
  onToggleSelectMany,
  onToggleItem,
  onSelectFolder,
  onSelectAddon,
  onInspectBundle,
  onOpenContextMenu,
  buildAddonDragSource,
  onStartPointerDrag,
}: {
  item: LibraryDisplayItem;
  layout: 'grid' | 'list';
  selectionKind: OrganizeSelection['kind'];
  currentNode: FolderTreeNode | null;
  tree: FolderTreeIndex;
  namePreference: AddonNamePreference;
  busy: boolean;
  showBatchBar: boolean;
  batchMode: boolean;
  validSelectedIds: ReadonlySet<string>;
  draggingAddonIdSet: ReadonlySet<string>;
  onToggleSelectMany: (ids: string[]) => void;
  onToggleItem: (addonIds: string[], next: boolean, singleAddon?: AddonSummary) => void;
  onSelectFolder: (folderId: string) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onInspectBundle: (bundleId: string) => void;
  onOpenContextMenu: (e: ReactMouseEvent, params: ItemContextMenuParams) => void;
  buildAddonDragSource: (
    addonIds: string[],
    primaryLabel: string,
    isBundle?: boolean,
  ) => OrganizeDragSource;
  onStartPointerDrag: (e: ReactPointerEvent<HTMLElement>, source: OrganizeDragSource) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  const view = (() => {
    if (item.kind === 'bundle') {
      const { bundle, allMembers, allKnownMembers } = item;
      const allMemberIds = bundle.memberAddonIds;
      const selectIds = allMembers.map((m) => m.id);
      const summary = summarizeBundle(allMembers);
      const loadingIds = summary.loading.map((m) => m.id);
      const selected = selectIds.length > 0 && selectIds.every((id) => validSelectedIds.has(id));
      const muted = summary.installed.length > 0 && summary.enabledInstalled.length === 0;
      const isBeingDragged = allMemberIds.some((id) => draggingAddonIdSet.has(id));
      const pres = resolveBundlePresentation(bundle, allMembers, allKnownMembers, filterCtx, t);
      const resolvedFid = tree.bundleToFolderId.get(bundle.id);
      const folderNode = resolvedFid ? (tree.byId.get(resolvedFid) ?? null) : null;
      const controlKind = resolveItemControlKind(folderNode, loadingIds.length === 0);
      const isBundleActive =
        controlKind === 'radio' ? summary.enabledLoading.length > 0 : summary.allLoadingEnabled;
      const metaNode = (
        <>
          <span>{formatBytes(summary.totalSize)}</span>
          {pres.visibleMapsCount > 0 && (
            <>
              <span>·</span>
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                <MapIcon size={11} />
                {pres.visibleMapsCount}
              </span>
            </>
          )}
        </>
      );

      return {
        isBundle: true,
        gridClassName: 'md-card l4a-bundle-card l4a-draggable-item',
        displayName: pres.displayName,
        safeLabel: pres.safeLabel,
        dragAddonIds: allMemberIds,
        selectIds,
        toggleIds: loadingIds,
        singleAddon: undefined as AddonSummary | undefined,
        selected,
        muted,
        isBeingDragged,
        overlayState: pres.overlayState,
        failureState: pres.failureState,
        statusPill: null,
        blurWholeCard: pres.blurWholeCard,
        pendingEvaluation: pres.pendingEvaluation,
        onReveal: pres.onReveal,
        onInspect: () => onInspectBundle(bundle.id),
        cover: pres.cover,
        bundlePartsCount: allMembers.length as number | undefined,
        listMeta: metaNode,
        gridMeta: metaNode,
        folderNode,
        folderPillText: formatRelativeFolderPill(folderNode, selectionKind, currentNode),
        showToggle: loadingIds.length > 0,
        controlKind,
        isEnabled: isBundleActive,
        radioActive: controlKind === 'radio' && isBundleActive,
        hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
        filePath: summary.firstPath ?? null,
      };
    }

    const { addon } = item;
    const pres = resolveAddonPresentation(addon, namePreference, filterCtx, t);
    const installed = addon.installState === 'installed';
    const folderId = tree.cohesiveAddonFolder.get(addon.id);
    const folderNode = folderId ? (tree.byId.get(folderId) ?? null) : null;
    const controlKind = resolveItemControlKind(folderNode, addon.primaryDir === 'workshop');
    const authorText = pres.cardFilter.redactMeta
      ? t('filter.redactedAuthor')
      : addon.author || t('common.unknown');
    const baseMeta = (
      <>
        <span className="l4a-truncate">{authorText}</span>
        <span>·</span>
        <span>{formatBytes(addon.fileSize)}</span>
      </>
    );
    const statusPill =
      addon.installState === 'missing_file' ? (
        <span className="md-pill" data-tone="error">
          {t('library.missingFile')}
        </span>
      ) : addon.installState === 'uninstalled_known' ? (
        <span className="md-pill" data-tone="surface">
          {t('scope.uninstalled')}
        </span>
      ) : null;

    return {
      isBundle: false,
      gridClassName: 'md-card l4a-draggable-item',
      displayName: pres.displayName,
      safeLabel: pres.safeLabel,
      dragAddonIds: [addon.id],
      selectIds: [addon.id],
      toggleIds: installed ? [addon.id] : [],
      singleAddon: addon as AddonSummary | undefined,
      selected: validSelectedIds.has(addon.id),
      muted: installed && !addon.enabled,
      isBeingDragged: draggingAddonIdSet.has(addon.id),
      overlayState: pres.overlayState,
      failureState: pres.failureState,
      statusPill,
      blurWholeCard: pres.blurWholeCard,
      pendingEvaluation: pres.pendingEvaluation,
      onReveal: pres.onReveal,
      onInspect: () => onSelectAddon(addon),
      cover: pres.cover,
      bundlePartsCount: undefined as number | undefined,
      listMeta: (
        <>
          {baseMeta}
          {addon.primaryDir && (
            <>
              <span>·</span>
              <span>
                {addon.primaryDir === 'loading'
                  ? t('library.loadingDir')
                  : t('library.workshopDir')}
              </span>
            </>
          )}
        </>
      ),
      gridMeta: baseMeta,
      folderNode,
      folderPillText: formatRelativeFolderPill(folderNode, selectionKind, currentNode),
      showToggle: installed,
      controlKind,
      isEnabled: addon.enabled,
      radioActive: installed && controlKind === 'radio' && addon.enabled,
      hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
      filePath: installed ? (addon.currentPath ?? null) : null,
    };
  })();

  const handlePrimaryClick = () => {
    if (batchMode) onToggleSelectMany(view.selectIds);
    else view.onInspect();
  };
  const handleOverlayReveal = () => {
    if (batchMode) onToggleSelectMany(view.selectIds);
    else view.onReveal();
  };
  const handleContextMenu = (e: ReactMouseEvent) =>
    onOpenContextMenu(e, {
      header: view.safeLabel,
      blurred: view.blurWholeCard,
      addonIds: view.dragAddonIds,
      toggleableIds: view.toggleIds,
      singleAddon: view.singleAddon,
      isEnabled: view.isEnabled,
      controlKind: view.controlKind,
      hasConflict: view.hasConflict,
      inFolder: Boolean(view.folderNode),
      filePath: view.filePath,
      onInspect: view.onInspect,
    });
  const handlePointerDown = (e: ReactPointerEvent<HTMLElement>) => {
    if (view.pendingEvaluation) return;
    onStartPointerDrag(e, buildAddonDragSource(view.dragAddonIds, view.safeLabel, view.isBundle));
  };

  const sharedContainerProps = {
    'data-selected': view.selected ? 'true' : 'false',
    'data-radio-active': view.radioActive ? 'true' : 'false',
    'data-muted': view.muted ? 'true' : 'false',
    'data-dragging': view.isBeingDragged ? 'true' : 'false',
    'data-blur-card': view.blurWholeCard ? 'true' : 'false',
    'data-pending-eval': view.pendingEvaluation ? 'true' : undefined,
    onContextMenu: handleContextMenu,
    onPointerDown: handlePointerDown,
  } as const;

  const checkboxNode = showBatchBar ? (
    <Checkbox
      checked={view.selected}
      label={view.safeLabel}
      onChange={() => onToggleSelectMany(view.selectIds)}
    />
  ) : null;
  const partsPill =
    view.bundlePartsCount !== undefined ? (
      <span className="md-pill" data-tone="secondary">
        <Layers size={11} />
        {t('library.bundleParts', { count: view.bundlePartsCount })}
      </span>
    ) : null;
  const coverNode = (
    <AddonCover compact={layout === 'list'} {...view.cover} title={view.displayName} />
  );
  const folderJumpBadge =
    view.folderNode && view.folderPillText ? (
      <FolderBadgeChip
        badge={{
          id: view.folderNode.folder.id,
          name: view.folderNode.folder.name,
          pathLabel: view.folderPillText,
          color: view.folderNode.folder.color,
          mode: view.folderNode.folder.mode,
        }}
        tooltip={t('organize.openFolder', { name: view.folderNode.pathLabel })}
        onClick={() => onSelectFolder(view.folderNode!.folder.id)}
      />
    ) : null;
  const toggleControl = view.showToggle ? (
    <ItemToggleControl
      controlKind={view.controlKind}
      checked={view.isEnabled}
      hasConflict={view.hasConflict}
      busy={busy}
      label={view.safeLabel}
      onToggle={(next) => onToggleItem(view.toggleIds, next, view.singleAddon)}
    />
  ) : null;

  if (layout === 'list') {
    return (
      <div className="l4a-list-row l4a-list-row-dense l4a-draggable-item" {...sharedContainerProps}>
        <FilterCardOverlay state={view.overlayState} onReveal={handleOverlayReveal} />
        <div
          className="l4a-blur-row-inner"
          inert={view.blurWholeCard || undefined}
          aria-hidden={view.blurWholeCard || undefined}
        >
          {checkboxNode}
          <div className="l4a-picker-thumb">{coverNode}</div>
          <button
            type="button"
            className="l4a-card-trigger l4a-list-main"
            onClick={handlePrimaryClick}
          >
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {partsPill}
              <span className="md-title-small l4a-truncate">{view.displayName}</span>
              <FilterFailureBadge state={view.failureState} />
              {view.statusPill}
            </div>
            <div className="l4a-addon-meta">{view.listMeta}</div>
          </button>
          <div className="l4a-list-trailing">
            {folderJumpBadge}
            {toggleControl}
          </div>
        </div>
      </div>
    );
  }

  return (
    <article className={view.gridClassName} data-clickable="true" {...sharedContainerProps}>
      <FilterCardOverlay state={view.overlayState} onReveal={handleOverlayReveal} />
      <div
        className="l4a-blur-card-inner"
        inert={view.blurWholeCard || undefined}
        aria-hidden={view.blurWholeCard || undefined}
      >
        <div className="l4a-addon-cover-wrap">
          <div
            className="l4a-card-trigger"
            style={{ height: '100%' }}
            onClick={handlePrimaryClick}
          >
            {coverNode}
          </div>
          <div className="l4a-cover-overlay-top">
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {checkboxNode && <span className="l4a-card-check">{checkboxNode}</span>}
              {partsPill}
            </div>
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              <FilterFailureBadge state={view.failureState} />
              {view.statusPill}
            </div>
          </div>
        </div>
        <div className="l4a-addon-card-body">
          <button type="button" className="l4a-card-trigger" onClick={handlePrimaryClick}>
            <div className="md-title-small l4a-truncate">{view.displayName}</div>
            <div className="l4a-addon-meta" style={{ marginTop: 4 }}>
              {view.gridMeta}
            </div>
          </button>
          <div className="l4a-addon-card-footer">
            <div className="l4a-card-folder-row">{folderJumpBadge}</div>
            {toggleControl}
          </div>
        </div>
      </div>
    </article>
  );
}
