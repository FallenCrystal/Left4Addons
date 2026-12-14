import { AddonGridCard } from './AddonGridCard';
import { BundleGridCard } from './BundleGridCard';
import type { LibraryFolderBadgeInfo, LibraryItemsViewProps } from './useLibraryItemState';

export type { LibraryFolderBadgeInfo };

export interface LibraryGridProps extends LibraryItemsViewProps {
  showBatchBar: boolean;
}

export function LibraryGrid(props: LibraryGridProps) {
  const { displayItems, getFolderBadge, getPriorityRank } = props;
  return (
    <div className="l4a-grid">
      {displayItems.map((entry) => {
        const folderBadge = getFolderBadge?.(entry) ?? null;
        const priorityRank = getPriorityRank?.(entry) ?? null;
        return entry.kind === 'bundle' ? (
          <BundleGridCard
            key={`bundle:${entry.bundle.id}`}
            entry={entry}
            ctx={props}
            folderBadge={folderBadge}
            priorityRank={priorityRank}
          />
        ) : (
          <AddonGridCard
            key={entry.addon.id}
            addon={entry.addon}
            ctx={props}
            folderBadge={folderBadge}
            priorityRank={priorityRank}
          />
        );
      })}
    </div>
  );
}
