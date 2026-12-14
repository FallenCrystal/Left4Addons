import type { MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  CheckSquare,
  Dices,
  Inbox,
  Layers,
  LayoutGrid,
  List,
  Package,
} from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import { formatBytes } from '../../../utils/format';
import {
  Button,
  Callout,
  EmptyState,
  FilterChip,
  IconButton,
  Select,
  Switch,
  type ContextMenuState,
} from '../../m3/primitives';
import type { LibrarySort } from '../library/helpers';
import { ExplorerBatchBar } from './ExplorerBatchBar';
import { ExplorerItemCard } from './ExplorerItemCard';
import { FolderBreadcrumbs } from './FolderBreadcrumbs';
import {
  FolderModeIcon,
  OrganizeContextBar,
  OrganizePaneHero,
  OrganizeSearchField,
} from './OrganizeShared';
import { FolderStatusPill, SubfolderTileGrid } from './SubfolderTileGrid';
import type { FolderTreeIndex, FolderTreeNode, OrganizeSelection } from './treeHelpers';
import { useFolderExplorerState } from './useFolderExplorerState';
import type { useOrganizeDragDrop } from './useOrganizeDragDrop';

export interface FolderExplorerPaneProps {
  selection: Extract<OrganizeSelection, { kind: 'all' | 'unorganized' | 'folder' }>;
  tree: FolderTreeIndex;
  dnd: ReturnType<typeof useOrganizeDragDrop>;
  addons: AddonSummary[];
  addonsById: Map<string, AddonSummary>;
  bundles: BundleRecord[];
  priorityRankById?: ReadonlyMap<string, number>;
  hiddenAddonIds: ReadonlySet<string>;
  namePreference: AddonNamePreference;
  collapseBundles: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  query: string;
  onQueryChange: (next: string) => void;
  busy: boolean;
  onSelect: (next: OrganizeSelection) => void;
  onToggleFolder: (folderId: string, enabled: boolean) => void;
  onRollFolder: (folderId: string) => void;
  onMoveAddonsToFolder: (addonIds: string[], folderId: string | null) => void;
  onOpenMoveDialog: (addonIds: string[]) => void;
  onCreateBundle: (addonIds: string[]) => void;
  onBoostPriority?: (addonIds: string[]) => void;
  onDemotePriority?: (addonIds: string[]) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onInspectBundle: (bundleId: string) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenContextMenu: (menu: ContextMenuState) => void;
  onFolderContextMenu: (e: ReactMouseEvent, node: FolderTreeNode) => void;
  onRootContextMenu: (e: ReactMouseEvent) => void;
}

export function FolderExplorerPane({
  selection,
  tree,
  dnd,
  addons,
  addonsById,
  bundles,
  priorityRankById,
  hiddenAddonIds,
  namePreference,
  collapseBundles,
  onToggleCollapseBundles,
  query,
  onQueryChange,
  busy,
  onSelect,
  onToggleFolder,
  onRollFolder,
  onMoveAddonsToFolder,
  onOpenMoveDialog,
  onCreateBundle,
  onBoostPriority,
  onDemotePriority,
  onToggleSingle,
  onBulkToggle,
  onSelectAddon,
  onInspectBundle,
  onOpenInFileManager,
  onOpenContextMenu,
  onFolderContextMenu,
  onRootContextMenu,
}: FolderExplorerPaneProps) {
  const { t } = useTranslation();
  const state = useFolderExplorerState({
    selection,
    tree,
    addons,
    addonsById,
    bundles,
    priorityRankById,
    hiddenAddonIds,
    namePreference,
    collapseBundles,
    query,
    busy,
    onOpenMoveDialog,
    onMoveAddonsToFolder,
    onCreateBundle,
    onBoostPriority,
    onDemotePriority,
    onToggleSingle,
    onBulkToggle,
    onOpenInFileManager,
    onOpenContextMenu,
  });

  const { currentNode } = state;
  const lockstepChecked = Boolean(
    currentNode &&
      currentNode.folder.mode === 'lockstep' &&
      currentNode.subtreeLoading.length > 0 &&
      currentNode.subtreeEnabledLoading.length === currentNode.subtreeLoading.length,
  );
  const isParentSingle = Boolean(
    currentNode &&
      (currentNode.folder.mode === 'single' || currentNode.folder.mode === 'single_random'),
  );
  const hasSingleConflict = Boolean(
    isParentSingle && currentNode && currentNode.activeLogicalUnits > 1,
  );
  const hasDirectRadioControls = Boolean(
    isParentSingle &&
      !state.includeSubtreeItems &&
      (state.visibleSubfolders.some((c) => c.subtreeLoading.length > 0) ||
        state.displayItems.some((i) =>
          i.kind === 'bundle'
            ? i.allMembers.some((m) => m.installState === 'installed' && m.primaryDir === 'loading')
            : i.addon.installState === 'installed' && i.addon.primaryDir === 'loading',
        )),
  );

  return (
    <div className="l4a-organize-explorer">
      {currentNode && (
        <FolderBreadcrumbs
          currentNode={currentNode}
          tree={tree}
          dnd={dnd}
          onSelect={onSelect}
          onFolderContextMenu={onFolderContextMenu}
        />
      )}

      {currentNode ? (
        <OrganizePaneHero
          icon={<FolderModeIcon mode={currentNode.folder.mode} open size={20} />}
          accentColor={currentNode.folder.color || undefined}
          title={currentNode.folder.name}
          pills={
            <>
              {currentNode.folder.mode !== 'normal' && (
                <span className="md-pill" data-tone="secondary">
                  {t(`organize.folderModes.${currentNode.folder.mode}`)}
                </span>
              )}
              <FolderStatusPill
                node={currentNode}
                addonsById={addonsById}
                namePreference={namePreference}
              />
            </>
          }
          meta={
            <div className="l4a-addon-meta" style={{ marginTop: 2 }}>
              <span>{t('common.items', { count: currentNode.recursiveItemCount })}</span>
              {currentNode.children.length > 0 && (
                <>
                  <span>·</span>
                  <span>{t('organize.subfolderCount', { count: currentNode.children.length })}</span>
                </>
              )}
              {currentNode.totalSize > 0 && (
                <>
                  <span>·</span>
                  <span>{formatBytes(currentNode.totalSize)}</span>
                </>
              )}
            </div>
          }
          extra={
            currentNode.folder.note ? (
              <p
                className="md-body-small l4a-truncate"
                style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
              >
                {currentNode.folder.note}
              </p>
            ) : null
          }
          onContextMenu={(e) => onFolderContextMenu(e, currentNode)}
          onOpenMenu={(e) => onFolderContextMenu(e, currentNode)}
          actions={
            <>
              {currentNode.folder.mode === 'lockstep' && currentNode.subtreeLoading.length > 0 && (
                <Switch
                  compact
                  checked={lockstepChecked}
                  disabled={busy}
                  label={t('organize.lockstepToggle')}
                  onChange={(next) => onToggleFolder(currentNode.folder.id, next)}
                />
              )}
              {currentNode.folder.mode === 'single_random' && (
                <Button
                  variant="filled"
                  size="sm"
                  disabled={busy || currentNode.subtreeLoading.length === 0}
                  icon={<Dices size={14} />}
                  onClick={() => onRollFolder(currentNode.folder.id)}
                >
                  {t('organize.rollRandom')}
                </Button>
              )}
            </>
          }
        />
      ) : (
        <OrganizeContextBar
          icon={selection.kind === 'unorganized' ? <Inbox size={18} /> : <Package size={18} />}
          title={
            selection.kind === 'unorganized' ? t('organize.viewUnorganized') : t('organize.viewAll')
          }
          countLabel={t('common.items', { count: state.displayItems.length })}
          subtitle={
            selection.kind === 'unorganized'
              ? t('organize.unorganizedHint')
              : t('organize.allViewHint')
          }
          onContextMenu={onRootContextMenu}
        />
      )}

      {hasSingleConflict && currentNode && (
        <Callout
          tone="error"
          icon={<AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 1 }} />}
        >
          <span className="md-body-small" style={{ flex: 1 }}>
            {t('organize.singleConflictBanner', { count: currentNode.activeLogicalUnits })}
          </span>
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            onClick={() => onToggleFolder(currentNode.folder.id, true)}
          >
            {t('organize.singleKeepOne')}
          </Button>
        </Callout>
      )}

      <div className="l4a-organize-subtoolbar">
        <OrganizeSearchField
          value={query}
          onChange={onQueryChange}
          placeholder={
            currentNode
              ? t('organize.searchCurrentFolder', { name: currentNode.folder.name })
              : t('organize.searchCurrentPage')
          }
        />
        {currentNode && currentNode.children.length > 0 && (
          <FilterChip
            label={t('organize.flattenSubfolders')}
            selected={state.flatten}
            onClick={state.toggleFlatten}
          />
        )}
        {state.hasCollapsibleBundles && onToggleCollapseBundles && (
          <FilterChip
            label={t('library.collapseBundles')}
            selected={collapseBundles}
            icon={<Layers size={14} />}
            onClick={() => onToggleCollapseBundles(!collapseBundles)}
          />
        )}
        <div className="l4a-subtoolbar-trailing">
          <Select<LibrarySort>
            ariaLabel={t('common.sort')}
            value={state.sortBy}
            onChange={state.setSortBy}
            options={[
              { value: 'title', label: t('sort.title') },
              { value: 'priority', label: t('sort.priority') },
              { value: 'size', label: t('sort.size') },
              { value: 'enabled', label: t('sort.enabled') },
              { value: 'disabled', label: t('sort.disabled') },
            ]}
          />
          <IconButton
            size="sm"
            label={state.layout === 'grid' ? t('library.listView') : t('library.gridView')}
            onClick={() => state.setLayout((l) => (l === 'grid' ? 'list' : 'grid'))}
          >
            {state.layout === 'grid' ? <List size={18} /> : <LayoutGrid size={18} />}
          </IconButton>
          <IconButton
            size="sm"
            label={t('library.batch')}
            active={state.showBatchBar}
            onClick={state.toggleBatchMode}
          >
            <CheckSquare size={17} />
          </IconButton>
        </div>
      </div>

      {state.showBatchBar && (
        <ExplorerBatchBar
          selectedCount={state.selectedArray.length}
          selectedLoadingCount={state.selectedLoadingIds.length}
          batchEnableConflictsSingle={state.batchEnableConflictsSingle}
          canBatchRemoveFromFolder={state.canBatchRemoveFromFolder}
          busy={busy}
          onSelectAll={state.selectAllItems}
          onOpenMoveDialog={() => onOpenMoveDialog(state.selectedArray)}
          onRemoveFromFolder={() => {
            onMoveAddonsToFolder(state.selectedArray, null);
            state.clearSelection();
          }}
          onBulkToggle={(enabled) => onBulkToggle(state.selectedLoadingIds, enabled)}
          onCreateBundle={() => onCreateBundle(state.selectedArray)}
          onClose={state.closeBatchBar}
        />
      )}

      <div
        style={{ display: 'contents' }}
        role={hasDirectRadioControls ? 'radiogroup' : undefined}
        aria-label={hasDirectRadioControls && currentNode ? currentNode.folder.name : undefined}
      >
        <SubfolderTileGrid
          subfolders={state.visibleSubfolders}
          addonsById={addonsById}
          namePreference={namePreference}
          isParentSingle={isParentSingle}
          hasSingleConflict={hasSingleConflict}
          busy={busy}
          dnd={dnd}
          onSelect={onSelect}
          onToggleFolder={onToggleFolder}
          onRollFolder={onRollFolder}
          onFolderContextMenu={onFolderContextMenu}
        />

        <section className="l4a-organize-section">
          {state.visibleSubfolders.length > 0 && state.displayItems.length > 0 && (
            <div className="l4a-section-heading">
              <span className="md-label-medium">{t('organize.addonsHeading')}</span>
            </div>
          )}
          {state.displayItems.length === 0 ? (
            state.visibleSubfolders.length === 0 ? (
              <EmptyState
                icon={
                  selection.kind === 'unorganized' ? <Inbox size={26} /> : <Package size={26} />
                }
                title={
                  state.trimmedQuery
                    ? t('common.noResults')
                    : selection.kind === 'unorganized'
                      ? t('organize.allOrganizedTitle')
                      : t('common.empty')
                }
              />
            ) : null
          ) : (
            <div className={state.layout === 'grid' ? 'l4a-grid' : 'l4a-list'}>
              {state.displayItems.map((item) => (
                <ExplorerItemCard
                  key={item.kind === 'bundle' ? `bundle:${item.bundle.id}` : item.addon.id}
                  item={item}
                  layout={state.layout}
                  selectionKind={selection.kind}
                  currentNode={currentNode}
                  tree={tree}
                  namePreference={namePreference}
                  busy={busy}
                  showBatchBar={state.showBatchBar}
                  batchMode={state.batchMode}
                  validSelectedIds={state.validSelectedIds}
                  draggingAddonIdSet={dnd.draggingAddonIdSet}
                  onToggleSelectMany={state.toggleSelectMany}
                  onToggleItem={state.toggleItem}
                  onSelectFolder={(id) => onSelect({ kind: 'folder', id })}
                  onSelectAddon={onSelectAddon}
                  onInspectBundle={onInspectBundle}
                  onOpenContextMenu={state.openItemContextMenu}
                  buildAddonDragSource={state.buildAddonDragSource}
                  onStartPointerDrag={dnd.startPointerDrag}
                />
              ))}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
