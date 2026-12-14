import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  IpcError,
  type AddonSummary,
  type SearchQuery,
  type SearchResponse,
  type SearchSource,
  type WorkshopDependency,
  type WorkshopFileType,
  type WorkshopItemRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  hasFilterableWorkshopContent,
  matchesEvaluatedAddonTitle,
  resolveCardFilterState,
  resolveWorkshopVerdict,
  workshopFilterKey,
} from '../../../utils/contentFilter';
import {
  extractWorkshopIdInput,
  extractWorkshopLinkId,
  formatErrorMessage,
} from '../../../utils/format';

const STEAM_ONLY_SORTS = new Set(['trend', 'toprated']);
const CATALOG_ONLY_SORTS = new Set(['updated_asc', 'title']);

export const WORKSHOP_TAGS = [
  'Campaigns',
  'Maps',
  'Survivors',
  'Weapons',
  'Sounds',
  'Scripts',
  'Infected',
  'UI',
] as const;

export interface WorkshopSearchParams {
  query: string;
  fileType: WorkshopFileType;
  searchSource?: SearchSource;
  untypedDirect: boolean;
  tag?: string;
  sort: string;
  page: number;
  retryNonce: number;
}

export interface WorkshopSearchError {
  unsupported: boolean;
  message: string;
}

export function isUntypedDirectWorkshopQuery(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return false;
  if (extractWorkshopLinkId(trimmed) !== null) return true;
  const parsedId = extractWorkshopIdInput(trimmed);
  if (parsedId === null) return false;
  return trimmed.startsWith('#') || /^\d{6,}$/.test(trimmed);
}

export function isMalformedDirectWorkshopQuery(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed || extractWorkshopIdInput(trimmed) !== null) return false;
  return (
    trimmed.startsWith('#') ||
    /^\d+$/.test(trimmed) ||
    /^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed) ||
    /^(?:www\.)?steamcommunity\.com(?:\/|$)/i.test(trimmed)
  );
}

export function useWorkshopSearch(onSearch: (query: SearchQuery) => Promise<SearchResponse>) {
  const { i18n } = useTranslation();
  const searchLanguage = i18n.language?.trim() || undefined;
  const [trackedLanguage, setTrackedLanguage] = useState(searchLanguage);
  const [draftQuery, setDraftQuery] = useState('');
  const [searchParams, setSearchParams] = useState<WorkshopSearchParams>({
    query: '',
    fileType: 'item',
    searchSource: undefined,
    untypedDirect: false,
    tag: undefined,
    sort: 'relevance',
    page: 1,
    retryNonce: 0,
  });

  if (trackedLanguage !== searchLanguage) {
    setTrackedLanguage(searchLanguage);
    if (searchParams.page !== 1) {
      setSearchParams((prev) => (prev.page === 1 ? prev : { ...prev, page: 1 }));
    }
  }

  const [searchResult, setSearchResult] = useState<{
    reqKey: string;
    response: SearchResponse | null;
    error: WorkshopSearchError | null;
  } | null>(null);

  const searchSeqRef = useRef(0);
  const reqKey = JSON.stringify({ ...searchParams, language: searchLanguage });

  useEffect(() => {
    searchSeqRef.current += 1;
    const seq = searchSeqRef.current;
    let active = true;
    const trimmed = searchParams.query.trim();
    const normalizedQuery =
      trimmed && /^(?:www\.)?steamcommunity\.com\//i.test(trimmed) && extractWorkshopLinkId(trimmed)
        ? `https://${trimmed}`
        : trimmed || undefined;
    const effectiveQueryFileType = searchParams.untypedDirect
      ? undefined
      : isUntypedDirectWorkshopQuery(trimmed)
        ? searchParams.fileType
        : searchParams.fileType === 'item'
          ? undefined
          : searchParams.fileType;

    void onSearch({
      query: normalizedQuery,
      tag: searchParams.tag,
      sort: searchParams.sort === 'relevance' ? undefined : searchParams.sort,
      page: searchParams.page,
      pageSize: 24,
      language: searchLanguage,
      fileType: effectiveQueryFileType,
      searchSource: searchParams.searchSource,
    })
      .then((res) => {
        if (!active || seq !== searchSeqRef.current) return;
        setSearchResult({ reqKey, response: res, error: null });
      })
      .catch((err) => {
        if (!active || seq !== searchSeqRef.current) return;
        const unsupported = err instanceof IpcError && err.code === 'unsupported';
        setSearchResult({
          reqKey,
          response: null,
          error: {
            unsupported,
            message: formatErrorMessage(err),
          },
        });
      });

    return () => {
      active = false;
    };
  }, [searchParams, reqKey, searchLanguage, onSearch]);

  const loading = searchResult?.reqKey !== reqKey;
  const response = searchResult?.response ?? null;
  const searchError = searchResult?.error ?? null;
  const malformedDirectSubmitted = isMalformedDirectWorkshopQuery(searchParams.query);
  const safePageSize = response ? Math.max(1, response.pageSize) : 24;
  const totalPages = response ? Math.max(1, Math.ceil(response.total / safePageSize)) : 1;
  const displayPage = loading && response ? response.page : searchParams.page;

  const submitQuery = useCallback((queryText: string) => {
    const isUntypedDirect = isUntypedDirectWorkshopQuery(queryText);
    setSearchParams((prev) => {
      const nextFileType: WorkshopFileType = isUntypedDirect ? 'item' : prev.fileType;
      const nextTag = isUntypedDirect ? undefined : prev.tag;
      const unchanged =
        prev.query === queryText &&
        prev.page === 1 &&
        prev.fileType === nextFileType &&
        prev.untypedDirect === isUntypedDirect &&
        prev.tag === nextTag;
      return {
        ...prev,
        query: queryText,
        fileType: nextFileType,
        untypedDirect: isUntypedDirect,
        tag: nextTag,
        page: 1,
        retryNonce: unchanged ? prev.retryNonce + 1 : prev.retryNonce,
      };
    });
  }, []);

  const clearQuery = useCallback(() => {
    setDraftQuery('');
    setSearchParams((prev) => ({
      ...prev,
      query: '',
      untypedDirect: false,
      page: 1,
    }));
  }, []);

  const retrySearch = useCallback(() => {
    setSearchParams((prev) => ({ ...prev, retryNonce: prev.retryNonce + 1 }));
  }, []);

  const setSort = useCallback((sort: string) => {
    setSearchParams((prev) => ({ ...prev, sort, page: 1 }));
  }, []);

  const setFileType = useCallback((next: WorkshopFileType) => {
    setSearchParams((prev) =>
      prev.fileType === next && !prev.untypedDirect
        ? prev
        : { ...prev, fileType: next, untypedDirect: false, page: 1 },
    );
  }, []);

  const setSearchSource = useCallback((nextSource: SearchSource | undefined) => {
    setSearchParams((prev) => {
      if (prev.searchSource === nextSource) return prev;
      const incompatibleSort =
        nextSource === 'steam'
          ? CATALOG_ONLY_SORTS.has(prev.sort)
          : STEAM_ONLY_SORTS.has(prev.sort);
      return {
        ...prev,
        searchSource: nextSource,
        sort: incompatibleSort ? 'relevance' : prev.sort,
        page: 1,
      };
    });
  }, []);

  const setTag = useCallback((tag: string | undefined) => {
    setSearchParams((prev) => ({ ...prev, tag, page: 1 }));
  }, []);

  const setPage = useCallback((page: number) => {
    setSearchParams((prev) => ({ ...prev, page }));
  }, []);

  return {
    draftQuery,
    setDraftQuery,
    searchParams,
    loading,
    response,
    searchError,
    malformedDirectSubmitted,
    totalPages,
    displayPage,
    submitQuery,
    clearQuery,
    retrySearch,
    setSort,
    setFileType,
    setSearchSource,
    setTag,
    setPage,
  };
}

export function useWorkshopFilterSync({
  response,
  searchParams,
  activeItem,
  effectiveActiveDependencies,
  localByWorkshopId,
}: {
  response: SearchResponse | null;
  searchParams: WorkshopSearchParams;
  activeItem: WorkshopItemRecord | null;
  effectiveActiveDependencies: readonly WorkshopDependency[];
  localByWorkshopId: ReadonlyMap<string, AddonSummary>;
}) {
  const filterCtx = useContentFilterContext();
  const {
    filterConfig,
    verdicts,
    evaluatedRevisions,
    failedTargetKeys,
    prioritizeFilterTargets,
    registerWorkshopItems,
  } = filterCtx;

  const [showingFilteredCards, setShowingFilteredCards] = useState(false);

  const filterResetKey = `${searchParams.query}|${searchParams.fileType}|${searchParams.searchSource ?? ''}|${searchParams.untypedDirect}|${searchParams.tag ?? ''}|${searchParams.sort}|${searchParams.page}`;
  const [trackedFilterResetKey, setTrackedFilterResetKey] = useState(filterResetKey);
  if (trackedFilterResetKey !== filterResetKey) {
    setTrackedFilterResetKey(filterResetKey);
    if (showingFilteredCards) {
      setShowingFilteredCards(false);
    }
  }

  // Use the fetched detail in the list as well so a visible item has a single scored revision.
  const displayedItems = useMemo(
    () => (response?.items ?? []).map((item) =>
      activeItem?.workshopId === item.workshopId ? activeItem : item,
    ),
    [activeItem, response?.items],
  );

  const prioritizedVisibleWorkshopKeysSig = useMemo(() => {
    const keys: string[] = [];
    const seen = new Set<string>();
    const limit = 24;
    for (const item of displayedItems) {
      if (keys.length >= limit) break;
      const verdict = resolveWorkshopVerdict(item, filterCtx);
      if (verdict === null || (verdict !== undefined && verdict.complete !== false)) continue;
      const key = workshopFilterKey(item.workshopId);
      if (!seen.has(key)) {
        seen.add(key);
        keys.push(key);
      }
    }
    return keys.join('\0');
  }, [displayedItems, filterCtx]);

  const activeDetailPriorityKeysSig = useMemo(() => {
    if (!activeItem) return '';
    const keys: string[] = [];
    const seen = new Set<string>();
    const pushKey = (key: string) => {
      if (!seen.has(key)) {
        seen.add(key);
        keys.push(key);
      }
    };
    pushKey(workshopFilterKey(activeItem.workshopId));
    for (const dep of effectiveActiveDependencies) {
      const depTitle = dep.title?.trim();
      if (!depTitle) continue;
      const depLocal = localByWorkshopId.get(dep.workshopId);
      if (
        filterConfig.applyToLibrary &&
        depLocal &&
        matchesEvaluatedAddonTitle(depLocal, depTitle)
      ) {
        pushKey(addonFilterKey(depLocal.id));
      } else {
        pushKey(workshopFilterKey(dep.workshopId));
      }
    }
    return keys.join('\0');
  }, [activeItem, effectiveActiveDependencies, filterConfig.applyToLibrary, localByWorkshopId]);

  useEffect(() => {
    if (activeItem) {
      registerWorkshopItems([activeItem], { priority: 'urgent' });
    }
    const visibleBatch = activeItem
      ? displayedItems.filter((item) => item !== activeItem)
      : displayedItems;
    if (visibleBatch.length > 0) {
      registerWorkshopItems(visibleBatch, { priority: 'front' });
    }
    if (activeItem && effectiveActiveDependencies.length > 0) {
      const covered = new Set<string>(displayedItems.map((item) => item.workshopId));
      covered.add(activeItem.workshopId);
      const depStubs: WorkshopItemRecord[] = [];
      for (const dep of effectiveActiveDependencies) {
        const depTitle = dep.title?.trim();
        if (!depTitle || covered.has(dep.workshopId)) continue;
        const depLocal = localByWorkshopId.get(dep.workshopId);
        if (
          filterConfig.applyToLibrary &&
          depLocal &&
          matchesEvaluatedAddonTitle(depLocal, depTitle)
        ) {
          continue;
        }
        covered.add(dep.workshopId);
        depStubs.push({
          workshopId: dep.workshopId,
          fileType: 'item',
          status: 'active',
          title: depTitle,
          tags: [],
          dependencies: [],
          collectionChildren: [],
          source: activeItem.source,
          fetchedAt: activeItem.fetchedAt,
        });
      }
      if (depStubs.length > 0) {
        registerWorkshopItems(depStubs, { onlyIfMissing: true, priority: 'front' });
      }
    }
  }, [
    displayedItems,
    activeItem,
    effectiveActiveDependencies,
    filterConfig.applyToLibrary,
    localByWorkshopId,
    registerWorkshopItems,
  ]);

  useEffect(() => {
    prioritizeFilterTargets(
      prioritizedVisibleWorkshopKeysSig ? prioritizedVisibleWorkshopKeysSig.split('\0') : [],
      { owner: 'workshop-visible' },
    );
  }, [prioritizedVisibleWorkshopKeysSig, prioritizeFilterTargets]);

  useEffect(() => {
    prioritizeFilterTargets(
      activeDetailPriorityKeysSig ? activeDetailPriorityKeysSig.split('\0') : [],
      { urgent: true, owner: 'workshop-detail' },
    );
  }, [activeDetailPriorityKeysSig, prioritizeFilterTargets]);

  useEffect(() => {
    return () => {
      prioritizeFilterTargets([], { urgent: true, owner: 'workshop-detail' });
      prioritizeFilterTargets([], { owner: 'workshop-visible' });
    };
  }, [prioritizeFilterTargets]);

  const { visibleItems, filteredOutCount } = useMemo(() => {
    let hiddenCount = 0;
    const out: WorkshopItemRecord[] = [];
    for (const item of displayedItems) {
      const key = workshopFilterKey(item.workshopId);
      const state = resolveCardFilterState({
        config: filterConfig,
        scope: 'workshop',
        verdict: resolveWorkshopVerdict(item, { verdicts, evaluatedRevisions }),
        hasTargetFailed: failedTargetKeys.has(key),
        hasContent: hasFilterableWorkshopContent(item),
      });
      if (state.hiddenCard) {
        hiddenCount += 1;
        if (!showingFilteredCards) {
          continue;
        }
      }
      out.push(item);
    }
    return { visibleItems: out, filteredOutCount: hiddenCount };
  }, [
    displayedItems,
    filterConfig,
    verdicts,
    evaluatedRevisions,
    failedTargetKeys,
    showingFilteredCards,
  ]);

  return {
    showingFilteredCards,
    setShowingFilteredCards,
    displayedItems,
    visibleItems,
    filteredOutCount,
  };
}
