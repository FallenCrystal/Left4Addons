import { useTranslation } from 'react-i18next';
import { Check, FolderTree, Layers, RotateCcw } from 'lucide-react';
import { Button, Checkbox, FilterChip } from '../../m3/primitives';
import { OrganizeSearchField } from './OrganizeShared';
import type { PriorityScope } from './priorityHelpers';

export function PriorityToolbar({
  scope,
  onScopeChange,
  disabledRowsCount,
  query,
  onQueryChange,
  hasCollapsibleBundles,
  collapseBundles,
  onToggleCollapseBundles,
  showReapplySaved,
  onReapplySaved,
  hasFolderRoots,
  canSortByFolders,
  onSortByFolders,
  customOrderActive,
  onReset,
  busy,
}: {
  scope: PriorityScope;
  onScopeChange: (next: PriorityScope) => void;
  disabledRowsCount: number;
  query: string;
  onQueryChange: (next: string) => void;
  hasCollapsibleBundles: boolean;
  collapseBundles: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  showReapplySaved: boolean;
  onReapplySaved: () => void;
  hasFolderRoots: boolean;
  canSortByFolders: boolean;
  onSortByFolders: () => void;
  customOrderActive: boolean;
  onReset: () => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div className="l4a-organize-subtoolbar l4a-priority-toolbar">
      <label className="l4a-priority-scope-check">
        <Checkbox
          checked={scope === 'all'}
          label={t('priority.showDisabled')}
          onChange={(checked) => onScopeChange(checked ? 'all' : 'enabled')}
        />
        <span className="md-label-medium">{t('priority.showDisabled')}</span>
        {disabledRowsCount > 0 && (
          <span className="md-segmented-count">{disabledRowsCount}</span>
        )}
      </label>

      <OrganizeSearchField
        value={query}
        placeholder={t('priority.searchPlaceholder')}
        onChange={onQueryChange}
      />

      {hasCollapsibleBundles && onToggleCollapseBundles && (
        <FilterChip
          label={t('library.collapseBundles')}
          selected={collapseBundles}
          icon={<Layers size={14} />}
          onClick={() => onToggleCollapseBundles(!collapseBundles)}
        />
      )}

      <div className="l4a-spacer" />

      {showReapplySaved && (
        <Button
          variant="filled"
          size="sm"
          disabled={busy}
          icon={<Check size={14} />}
          onClick={onReapplySaved}
        >
          {t('priority.reapplySaved')}
        </Button>
      )}

      {hasFolderRoots && (
        <Button
          variant="tonal"
          size="sm"
          disabled={busy || !canSortByFolders}
          icon={<FolderTree size={14} />}
          onClick={onSortByFolders}
        >
          {t('priority.sortByFolders')}
        </Button>
      )}

      {customOrderActive && (
        <Button
          variant="text"
          size="sm"
          disabled={busy}
          icon={<RotateCcw size={14} />}
          onClick={onReset}
        >
          {t('priority.resetDefault')}
        </Button>
      )}
    </div>
  );
}
