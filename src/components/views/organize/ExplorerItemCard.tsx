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
  if (selectionKind === 'folder' && currentNode && folderNode.folder.id !== currentNode.folder.id) {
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
        tooltip={t(nextEnabled ? 'organize.singleClickToSelect' : 'organize.singleClickToDisable')}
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
      const selectIds = allMembers.map((m) => m.id);
      const summary = summarizeBundle(allMembers);
      const loadingIds = summary.loading.map((m) => m.id);
      const pres = resolveBundlePresentation(bundle, allMembers, allKnownMembers, filterCtx, t);
      const folderNode = tree.byId.get(tree.bundleToFolderId.get(bundle.id) ?? '') ?? null;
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
        pres,
        dragAddonIds: bundle.memberAddonIds,
        selectIds,
        toggleIds: loadingIds,
        singleAddon: undefined as AddonSummary | undefined,
        selected: selectIds.length > 0 && selectIds.every((id) => validSelectedIds.has(id)),
        muted: summary.installed.length > 0 && summary.enabledInstalled.length === 0,
        isBeingDragged: bundle.memberAddonIds.some((id) => draggingAddonIdSet.has(id)),
        statusPill: null,
        onInspect: () => onInspectBundle(bundle.id),
        bundlePartsCount: allMembers.length as number | undefined,
        listMeta: metaNode,
        gridMeta: metaNode,
        folderNode,
        showToggle: loadingIds.length > 0,
        controlKind,
        isEnabled: isBundleActive,
        radioActive: controlKind === 'radio' && isBundleActive,
        filePath: summary.firstPath ?? null,
      };
    }

    const { addon } = item;
    const pres = resolveAddonPresentation(addon, namePreference, filterCtx, t);
    const installed = addon.installState === 'installed';
    const folderNode = tree.byId.get(tree.cohesiveAddonFolder.get(addon.id) ?? '') ?? null;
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
      pres,
      dragAddonIds: [addon.id],
      selectIds: [addon.id],
      toggleIds: installed ? [addon.id] : [],
      singleAddon: addon as AddonSummary | undefined,
      selected: validSelectedIds.has(addon.id),
      muted: installed && !addon.enabled,
      isBeingDragged: draggingAddonIdSet.has(addon.id),
      statusPill,
      onInspect: () => onSelectAddon(addon),
      bundlePartsCount: undefined as number | undefined,
      listMeta: (
        <>
          {baseMeta}
          {addon.primaryDir && (
            <>
              <span>·</span>
              <span>
                {t(addon.primaryDir === 'loading' ? 'library.loadingDir' : 'library.workshopDir')}
              </span>
            </>
          )}
        </>
      ),
      gridMeta: baseMeta,
      folderNode,
      showToggle: installed,
      controlKind,
      isEnabled: addon.enabled,
      radioActive: installed && controlKind === 'radio' && addon.enabled,
      filePath: installed ? (addon.currentPath ?? null) : null,
    };
  })();

  const { pres, folderNode } = view;
  const hasConflict = Boolean(folderNode && folderNode.activeLogicalUnits > 1);
  const folderPillText = formatRelativeFolderPill(folderNode, selectionKind, currentNode);

  const handlePrimaryClick = () =>
    batchMode ? onToggleSelectMany(view.selectIds) : view.onInspect();
  const handleOverlayReveal = () =>
    batchMode ? onToggleSelectMany(view.selectIds) : pres.onReveal();

  const sharedContainerProps = {
    'data-selected': view.selected ? 'true' : 'false',
    'data-radio-active': view.radioActive ? 'true' : 'false',
    'data-muted': view.muted ? 'true' : 'false',
    'data-dragging': view.isBeingDragged ? 'true' : 'false',
    'data-blur-card': pres.blurWholeCard ? 'true' : 'false',
    'data-pending-eval': pres.pendingEvaluation ? 'true' : undefined,
    onContextMenu: (e: ReactMouseEvent) =>
      onOpenContextMenu(e, {
        header: pres.safeLabel,
        blurred: pres.blurWholeCard,
        addonIds: view.dragAddonIds,
        toggleableIds: view.toggleIds,
        singleAddon: view.singleAddon,
        isEnabled: view.isEnabled,
        controlKind: view.controlKind,
        hasConflict,
        inFolder: Boolean(folderNode),
        filePath: view.filePath,
        onInspect: view.onInspect,
      }),
    onPointerDown: (e: ReactPointerEvent<HTMLElement>) => {
      if (!pres.pendingEvaluation) {
        onStartPointerDrag(e, buildAddonDragSource(view.dragAddonIds, pres.safeLabel, view.isBundle));
      }
    },
  } as const;

  const checkboxNode = showBatchBar ? (
    <Checkbox
      checked={view.selected}
      label={pres.safeLabel}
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
    <AddonCover compact={layout === 'list'} {...pres.cover} title={pres.displayName} />
  );
  const folderJumpBadge =
    folderNode && folderPillText ? (
      <FolderBadgeChip
        badge={{
          id: folderNode.folder.id,
          name: folderNode.folder.name,
          pathLabel: folderPillText,
          color: folderNode.folder.color,
          mode: folderNode.folder.mode,
        }}
        tooltip={t('organize.openFolder', { name: folderNode.pathLabel })}
        onClick={() => onSelectFolder(folderNode.folder.id)}
      />
    ) : null;
  const toggleControl = view.showToggle ? (
    <ItemToggleControl
      controlKind={view.controlKind}
      checked={view.isEnabled}
      hasConflict={hasConflict}
      busy={busy}
      label={pres.safeLabel}
      onToggle={(next) => onToggleItem(view.toggleIds, next, view.singleAddon)}
    />
  ) : null;

  const innerA11y = {
    inert: pres.blurWholeCard || undefined,
    'aria-hidden': pres.blurWholeCard || undefined,
  };

  if (layout === 'list') {
    return (
      <div className="l4a-list-row l4a-list-row-dense l4a-draggable-item" {...sharedContainerProps}>
        <FilterCardOverlay state={pres.overlayState} onReveal={handleOverlayReveal} />
        <div className="l4a-blur-row-inner" {...innerA11y}>
          {checkboxNode}
          <div className="l4a-picker-thumb">{coverNode}</div>
          <button
            type="button"
            className="l4a-card-trigger l4a-list-main"
            onClick={handlePrimaryClick}
          >
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {partsPill}
              <span className="md-title-small l4a-truncate">{pres.displayName}</span>
              <FilterFailureBadge state={pres.failureState} />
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
      <FilterCardOverlay state={pres.overlayState} onReveal={handleOverlayReveal} />
      <div className="l4a-blur-card-inner" {...innerA11y}>
        <div className="l4a-addon-cover-wrap">
          <div className="l4a-card-trigger" style={{ height: '100%' }} onClick={handlePrimaryClick}>
            {coverNode}
          </div>
          <div className="l4a-cover-overlay-top">
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {checkboxNode && <span className="l4a-card-check">{checkboxNode}</span>}
              {partsPill}
            </div>
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              <FilterFailureBadge state={pres.failureState} />
              {view.statusPill}
            </div>
          </div>
        </div>
        <div className="l4a-addon-card-body">
          <button type="button" className="l4a-card-trigger" onClick={handlePrimaryClick}>
            <div className="md-title-small l4a-truncate">{pres.displayName}</div>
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
