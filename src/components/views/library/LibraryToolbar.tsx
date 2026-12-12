import { useTranslation } from 'react-i18next';
import {
  ArrowUpCircle,
  CheckSquare,
  CloudOff,
  EyeOff,
  LayoutGrid,
  Layers,
  List,
  ListFilter,
  RefreshCw,
  Tag,
} from 'lucide-react';
import {
  Button,
  FilterChip,
  IconButton,
  SearchField,
  SegmentedButton,
  Select,
} from '../../m3/primitives';
import type {
  ExternalAddonFilter,
  LibraryScope,
  LibraryScopeCounts,
  LibrarySort,
} from './helpers';

export interface LibraryToolbarProps {
  query: string;
  onQueryChange: (next: string) => void;
  sortBy: LibrarySort;
  onSortChange: (next: LibrarySort) => void;
  layout: 'grid' | 'list';
  onToggleLayout: () => void;
  showBatchBar: boolean;
  onToggleBatch: () => void;
  syncing: boolean;
  onSync: () => void;
  scope: LibraryScope;
  onScopeChange: (next: LibraryScope) => void;
  counts: LibraryScopeCounts;
  hasCategories: boolean;
  effectiveCategory: string;
  categoryOptions: Array<{ value: string; label: string; count: number }>;
  onCategoryChange: (next: string) => void;
  hasContentTags?: boolean;
  effectiveContentTag?: string;
  contentTagOptions?: Array<{ value: string; label: string; count: number }>;
  onContentTagChange?: (next: string) => void;
  hasCollapsibleBundles: boolean;
  collapseBundles: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  externalFilter: ExternalAddonFilter | null;
  onClearExternalFilter: () => void;
  filteredOutCount?: number;
  showingFilteredCards?: boolean;
  onToggleShowFilteredCards?: () => void;
}

export function LibraryToolbar({
  query,
  onQueryChange,
  sortBy,
  onSortChange,
  layout,
  onToggleLayout,
  showBatchBar,
  onToggleBatch,
  syncing,
  onSync,
  scope,
  onScopeChange,
  counts,
  hasCategories,
  effectiveCategory,
  categoryOptions,
  onCategoryChange,
  hasContentTags = false,
  effectiveContentTag = 'All',
  contentTagOptions = [],
  onContentTagChange,
  hasCollapsibleBundles,
  collapseBundles,
  onToggleCollapseBundles,
  externalFilter,
  onClearExternalFilter,
  filteredOutCount = 0,
  showingFilteredCards = false,
  onToggleShowFilteredCards,
}: LibraryToolbarProps) {
  const { t } = useTranslation();

  const allScopeOptions: Array<{ value: LibraryScope; label: string; count: number }> = [
    { value: 'all', label: t('scope.all'), count: counts.all },
    { value: 'loading', label: t('scope.loading'), count: counts.loading },
    { value: 'workshop', label: t('scope.workshop'), count: counts.workshop },
    { value: 'disabled', label: t('scope.disabled'), count: counts.disabled },
  ];
  const scopeOptions = allScopeOptions.filter((opt) => opt.value === 'all' || opt.count > 0);

  return (
    <>
      <header className="l4a-view-header">
        <SearchField
          value={query}
          onChange={onQueryChange}
          placeholder={t('library.searchPlaceholder')}
          ariaLabel={t('common.search')}
          clearLabel={t('common.clear')}
          iconSize={18}
        />

        <Select<LibrarySort>
          ariaLabel={t('common.sort')}
          value={sortBy}
          onChange={onSortChange}
          options={[
            { value: 'title', label: t('sort.title') },
            { value: 'priority', label: t('sort.priority') },
            { value: 'size', label: t('sort.size') },
            { value: 'enabled', label: t('sort.enabled') },
            { value: 'disabled', label: t('sort.disabled') },
          ]}
        />

        <IconButton
          label={layout === 'grid' ? t('library.listView') : t('library.gridView')}
          onClick={onToggleLayout}
        >
          {layout === 'grid' ? <List size={20} /> : <LayoutGrid size={20} />}
        </IconButton>

        <IconButton label={t('library.batch')} active={showBatchBar} onClick={onToggleBatch}>
          <CheckSquare size={19} />
        </IconButton>

        <Button
          variant="tonal"
          disabled={syncing}
          icon={<RefreshCw size={16} className={syncing ? 'md-spin' : undefined} />}
          onClick={onSync}
        >
          {t('nav.sync')}
        </Button>
      </header>

      <div className="l4a-view-toolbar">
        <SegmentedButton<LibraryScope>
          ariaLabel={t('common.scope')}
          value={scope === 'updates' || scope === 'removed' ? 'all' : scope}
          onChange={onScopeChange}
          options={scopeOptions}
        />

        {hasCategories && (
          <Select<string>
            variant="filter"
            align="start"
            active={effectiveCategory !== 'All'}
            ariaLabel={t('library.category')}
            icon={<ListFilter size={14} />}
            value={effectiveCategory}
            onChange={onCategoryChange}
            options={categoryOptions}
          />
        )}

        {hasContentTags && onContentTagChange && (
          <Select<string>
            variant="filter"
            align="start"
            active={effectiveContentTag !== 'All'}
            ariaLabel={t('library.contentTag')}
            icon={<Tag size={14} />}
            value={effectiveContentTag}
            onChange={onContentTagChange}
            options={contentTagOptions}
          />
        )}
        {hasCollapsibleBundles && !externalFilter && onToggleCollapseBundles && (
          <FilterChip
            label={t('library.collapseBundles')}
            selected={collapseBundles}
            icon={<Layers size={14} />}
            onClick={() => onToggleCollapseBundles(!collapseBundles)}
          />
        )}

        {counts.updates > 0 && (
          <FilterChip
            label={t('scope.updates')}
            count={counts.updates}
            selected={scope === 'updates'}
            tone={scope === 'updates' ? 'default' : 'tertiary'}
            icon={<ArrowUpCircle size={14} />}
            onClick={() => onScopeChange(scope === 'updates' ? 'all' : 'updates')}
          />
        )}

        {counts.removed > 0 && (
          <FilterChip
            label={t('scope.removed')}
            count={counts.removed}
            selected={scope === 'removed'}
            tone={scope === 'removed' ? 'default' : 'error'}
            icon={<CloudOff size={14} />}
            onClick={() => onScopeChange(scope === 'removed' ? 'all' : 'removed')}
          />
        )}

        {filteredOutCount > 0 && (
          <FilterChip
            label={
              showingFilteredCards
                ? t('filter.filteredCountShowing', { count: filteredOutCount })
                : t('filter.filteredCount', { count: filteredOutCount })
            }
            selected={showingFilteredCards}
            tone={showingFilteredCards ? 'tertiary' : 'surface'}
            icon={<EyeOff size={14} />}
            onClick={onToggleShowFilteredCards}
            onRemove={showingFilteredCards ? onToggleShowFilteredCards : undefined}
          />
        )}

        {externalFilter && (
          <FilterChip
            label={externalFilter.label}
            selected
            onRemove={onClearExternalFilter}
            onClick={onClearExternalFilter}
          />
        )}
      </div>
    </>
  );
}
