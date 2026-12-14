import { useCallback, useRef, useState } from 'react';
import type { NavDestination } from '../components/layout/NavigationRail';
import type { ExternalAddonFilter } from '../components/views/LibraryView';
import type { SettingsSection } from '../components/views/SettingsView';
import type { OrganizeSelection } from '../components/views/organize/treeHelpers';

export function useWorkspaceNavigation() {
  const [destination, setDestination] = useState<NavDestination>('library');
  const [organizeSelectionReq, setOrganizeSelectionReq] = useState<{
    selection: OrganizeSelection;
    nonce: number;
  }>({ selection: { kind: 'all' }, nonce: 0 });
  const [settingsSection, setSettingsSection] = useState<SettingsSection>('paths');
  const [externalFilter, setExternalFilter] = useState<ExternalAddonFilter | null>(null);
  const [libraryContentTagReq, setLibraryContentTagReq] = useState<{
    tag: string;
    nonce: number;
  } | null>(null);
  const libraryContentTagNonceRef = useRef(0);

  const selectDestination = useCallback((next: NavDestination) => {
    setOrganizeSelectionReq((prev) =>
      prev.selection.kind === 'all' ? prev : { selection: { kind: 'all' }, nonce: prev.nonce },
    );
    setLibraryContentTagReq(null);
    setDestination(next);
  }, []);

  const openReconcile = useCallback(() => {
    setLibraryContentTagReq(null);
    setDestination('reconcile');
  }, []);

  const openFilterSettings = useCallback(() => {
    setLibraryContentTagReq(null);
    setSettingsSection('filter');
    setDestination('settings');
  }, []);

  const openGameSettings = useCallback(() => {
    setLibraryContentTagReq(null);
    setSettingsSection('game');
    setDestination('settings');
  }, []);

  const openBypassSettings = useCallback(() => {
    setSettingsSection('bypass');
    setDestination('settings');
  }, []);

  const openSourcesSettings = useCallback(() => {
    setSettingsSection('sources');
    setDestination('settings');
  }, []);

  const openLoadPriority = useCallback(() => {
    setLibraryContentTagReq(null);
    setOrganizeSelectionReq((prev) => ({
      selection: { kind: 'priority' },
      nonce: prev.nonce + 1,
    }));
    setDestination('organize');
  }, []);

  const openFolderInOrganize = useCallback((folderId: string) => {
    setLibraryContentTagReq(null);
    setOrganizeSelectionReq((prev) => ({
      selection: { kind: 'folder', id: folderId },
      nonce: prev.nonce + 1,
    }));
    setDestination('organize');
  }, []);

  const openFilterInLibrary = useCallback((filter: ExternalAddonFilter) => {
    setLibraryContentTagReq(null);
    setExternalFilter(filter);
    setDestination('library');
  }, []);

  const clearExternalFilter = useCallback(() => {
    setExternalFilter(null);
  }, []);

  const filterByContentTag = useCallback((tag: string) => {
    setExternalFilter(null);
    libraryContentTagNonceRef.current += 1;
    setLibraryContentTagReq({
      tag,
      nonce: libraryContentTagNonceRef.current,
    });
    setDestination('library');
  }, []);

  return {
    destination,
    organizeSelectionReq,
    settingsSection,
    setSettingsSection,
    externalFilter,
    clearExternalFilter,
    libraryContentTagReq,
    selectDestination,
    openReconcile,
    openFilterSettings,
    openGameSettings,
    openBypassSettings,
    openSourcesSettings,
    openLoadPriority,
    openFolderInOrganize,
    openFilterInLibrary,
    filterByContentTag,
  };
}
