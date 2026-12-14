import { LibraryAddonItem, LibraryBundleItem } from './LibraryItemShared';
import type { LibraryFolderBadgeInfo, LibraryItemsViewProps } from './useLibraryItemState';

export type { LibraryFolderBadgeInfo };

export interface LibraryGridProps extends LibraryItemsViewProps {
  showBatchBar: boolean;
}

function LibraryItemsLayout(props: LibraryItemsViewProps & { layout: 'grid' | 'list'; showBatchBar?: boolean }) {
  const { layout, displayItems, getFolderBadge, getPriorityRank } = props;
  return (
    <div className={layout === 'grid' ? 'l4a-grid' : 'l4a-list'}>
      {displayItems.map((entry) => {
        const folderBadge = getFolderBadge?.(entry) ?? null;
        const priorityRank = getPriorityRank?.(entry) ?? null;
        return entry.kind === 'bundle' ? (
          <LibraryBundleItem
            key={`bundle:${entry.bundle.id}`}
            layout={layout}
            entry={entry}
            ctx={props}
            showBatchBar={props.showBatchBar}
            folderBadge={folderBadge}
            priorityRank={priorityRank}
          />
        ) : (
          <LibraryAddonItem
            key={entry.addon.id}
            layout={layout}
            addon={entry.addon}
            ctx={props}
            showBatchBar={props.showBatchBar}
            folderBadge={folderBadge}
            priorityRank={priorityRank}
          />
        );
      })}
    </div>
  );
}

export function LibraryGrid(props: LibraryGridProps) {
  return <LibraryItemsLayout {...props} layout="grid" />;
}

export function LibraryList(props: LibraryItemsViewProps) {
  return <LibraryItemsLayout {...props} layout="list" />;
}
