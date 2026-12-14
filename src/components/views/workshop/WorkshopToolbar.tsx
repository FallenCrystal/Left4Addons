import { useTranslation } from 'react-i18next';
import { CloudDownload, EyeOff, Search, X } from 'lucide-react';
import type { SearchResponse, SearchSource, WorkshopFileType } from '../../../api/ipc';
import {
  Button,
  FilterChip,
  IconButton,
  LoadingIndicator,
  SegmentedButton,
  Select,
} from '../../m3/primitives';
import { WORKSHOP_TAGS } from './useWorkshopSearch';

type WorkshopSearchSourceOption = 'default' | SearchSource;

export interface WorkshopToolbarProps {
  draftQuery: string;
  onDraftQueryChange: (value: string) => void;
  onSubmitQuery: (query: string) => void;
  onClearQuery: () => void;
  sort: string;
  onSortChange: (sort: string) => void;
  displayedFileType: WorkshopFileType;
  onFileTypeChange: (fileType: WorkshopFileType) => void;
  searchSource?: SearchSource;
  onSearchSourceChange: (source: SearchSource | undefined) => void;
  selectedTag?: string;
  onTagChange: (tag: string | undefined) => void;
  filteredOutCount: number;
  showingFilteredCards: boolean;
  onToggleShowingFilteredCards: () => void;
  onHideFilteredCards: () => void;
  loading: boolean;
  response: SearchResponse | null;
  onImportSubscribed: () => void;
}

export function WorkshopToolbar({
  draftQuery,
  onDraftQueryChange,
  onSubmitQuery,
  onClearQuery,
  sort,
  onSortChange,
  displayedFileType,
  onFileTypeChange,
  searchSource,
  onSearchSourceChange,
  selectedTag,
  onTagChange,
  filteredOutCount,
  showingFilteredCards,
  onToggleShowingFilteredCards,
  onHideFilteredCards,
  loading,
  response,
  onImportSubscribed,
}: WorkshopToolbarProps) {
  const { t } = useTranslation();

  return (
    <>
      <header className="l4a-view-header">
        <form
          className="md-search-bar"
          onSubmit={(e) => {
            e.preventDefault();
            onSubmitQuery(draftQuery);
          }}
        >
          <Search
            size={18}
            style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
          />
          <input
            className="md-search-input"
            value={draftQuery}
            onChange={(e) => onDraftQueryChange(e.target.value)}
            placeholder={t('workshop.searchPlaceholder')}
            aria-label={t('workshop.searchPlaceholder')}
          />
          {draftQuery && (
            <IconButton
              size="sm"
              label={t('common.clear')}
              onClick={onClearQuery}
            >
              <X size={16} />
            </IconButton>
          )}
          <IconButton type="submit" size="sm" variant="tonal" label={t('common.search')}>
            <Search size={15} />
          </IconButton>
        </form>

        <Select
          ariaLabel={t('common.sort')}
          value={sort}
          onChange={onSortChange}
          options={
            searchSource === 'steam'
              ? [
                  { value: 'relevance', label: t('workshop.sort.relevance') },
                  { value: 'trend', label: t('workshop.sort.trend') },
                  { value: 'toprated', label: t('workshop.sort.toprated') },
                  { value: 'subscriptions', label: t('workshop.sort.subscriptions') },
                  { value: 'updated', label: t('workshop.sort.updated') },
                  { value: 'newest', label: t('workshop.sort.newest') },
                ]
              : [
                  { value: 'relevance', label: t('workshop.sort.relevance') },
                  { value: 'updated', label: t('workshop.sort.updated') },
                  { value: 'updated_asc', label: t('workshop.sort.updated_asc') },
                  { value: 'subscriptions', label: t('workshop.sort.subscriptions') },
                  { value: 'newest', label: t('workshop.sort.newest') },
                  { value: 'title', label: t('workshop.sort.title') },
                ]
          }
        />

        <Button
          variant="outlined"
          icon={<CloudDownload size={15} />}
          onClick={onImportSubscribed}
        >
          {t('workshop.importSubscribed')}
        </Button>
      </header>

      <div className="l4a-view-toolbar">
        <SegmentedButton<WorkshopFileType>
          ariaLabel={t('workshop.contentType')}
          value={displayedFileType}
          onChange={(next) => {
            if (next === displayedFileType) return;
            onFileTypeChange(next);
          }}
          options={[
            { value: 'item', label: t('workshop.type.item') },
            { value: 'collection', label: t('workshop.type.collection') },
          ]}
        />
        <SegmentedButton<WorkshopSearchSourceOption>
          ariaLabel={t('workshop.searchSource')}
          value={searchSource ?? 'default'}
          onChange={(next) => {
            onSearchSourceChange(next === 'default' ? undefined : next);
          }}
          options={[
            { value: 'default', label: t('workshop.searchSources.default') },
            { value: 'steam', label: t('workshop.searchSources.steam') },
            { value: 'catalog', label: t('workshop.searchSources.catalog') },
          ]}
        />
        <div className="md-chip-row">
          <FilterChip
            label={t('common.all')}
            selected={!selectedTag}
            onClick={() => onTagChange(undefined)}
          />
          {WORKSHOP_TAGS.map((tag) => (
            <FilterChip
              key={tag}
              label={t(`workshop.tags.${tag}`)}
              selected={selectedTag === tag}
              onClick={() => onTagChange(selectedTag === tag ? undefined : tag)}
            />
          ))}
        </div>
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
            onClick={onToggleShowingFilteredCards}
            onRemove={showingFilteredCards ? onHideFilteredCards : undefined}
          />
        )}
        <div className="l4a-spacer" />
        {loading && response && <LoadingIndicator size="sm" label={t('common.search')} />}
        {response && (
          <span className="md-pill" data-tone="surface">
            {t(`settings.provider.${response.source.replace(/_/g, '-')}`, {
              defaultValue: response.source,
            })}
          </span>
        )}
      </div>
    </>
  );
}
