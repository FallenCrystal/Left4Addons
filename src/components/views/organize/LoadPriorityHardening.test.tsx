import { act, cleanup, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import '../../../i18n';
import { setAppLanguage } from '../../../i18n';
import {
  createDefaultGameInstanceStatus,
  type AddonSummary,
  type BundleRecord,
  type FilterItemVerdict,
  type LoadPriorityApplyReport,
  type LoadPriorityState,
} from '../../../api/ipc';
import type { ContentFilterContextValue } from '../../../state/ContentFilterContext';
import type { DesktopClient, TranslateFn } from '../../../state/controller/types';
import { useOrganizeActions } from '../../../state/controller/useOrganizeActions';
import {
  addonFilterKey,
  buildAddonRevisionHint,
  createDefaultFilterConfig,
} from '../../../utils/contentFilter';
import { OrganizeView, type OrganizeViewProps } from '../OrganizeView';
import { matchesBundleSearch } from './helpers';

const makeAddon = (id: string, title: string, opts: Partial<AddonSummary> = {}): AddonSummary => ({
  id,
  title,
  installState: 'installed',
  primaryDir: 'loading',
  enabled: true,
  fileSize: 1024,
  filesCount: 1,
  categories: ['Skin'],
  maps: [],
  hasDummyBypass: false,
  remoteStatus: 'active',
  updateAvailable: false,
  addonInfo: {},
  ...opts,
});

const makeFilterCtx = (overrides: Partial<ContentFilterContextValue> = {}): ContentFilterContextValue => ({
  filterConfig: { ...createDefaultFilterConfig(), enabled: true, applyToLibrary: true, applyToWorkshop: true },
  verdicts: {},
  evaluatedRevisions: {},
  exclusionsByAddonId: new Map(),
  revealedCardIds: new Set(),
  failedTargetKeys: new Set(),
  revealCard: () => {},
  prioritizeFilterTargets: () => {},
  registerWorkshopItems: () => {},
  upsertFilterExclusion: async () => false,
  deleteFilterExclusion: async () => false,
  ...overrides,
});

const makeFlaggedVerdict = (targetKey: string, overrides: Partial<FilterItemVerdict> = {}): FilterItemVerdict => ({
  targetKey,
  flagged: true,
  decisionSource: 'model_direct_flag',
  evaluatedScore: 0.91,
  probabilities: {
    prob: 0.91,
    goreProb: 0.02,
    nsfwProb: 0.91,
    textProb: 0.9,
    titleProb: 0.9,
    descriptionProb: 0.2,
    imageProb: 0.1,
    perImageProbs: [0.1],
  },
  textSensitive: true,
  titleSensitive: true,
  descriptionSensitive: false,
  imageSensitive: false,
  evaluatedImageIndices: [0],
  sensitiveImageIndices: [],
  complete: true,
  evaluatedAt: '2026-12-13T00:00:00Z',
  ...overrides,
});

const noop = () => {};

describe('LoadPriority hardening regressions', () => {
  beforeEach(() => setAppLanguage('en'));
  afterEach(() => cleanup());

  it('clears unsaved priorityDraftOverride when loadPriority commits an external reorder', () => {
    const addons = [makeAddon('ws:1', 'Alpha'), makeAddon('ws:2', 'Beta'), makeAddon('ws:3', 'Gamma')];
    const initialPriority: LoadPriorityState = {
      customOrderActive: true,
      orderedAddonIds: ['ws:1', 'ws:2', 'ws:3'],
      addonlistFound: true,
      addonlistOutOfSync: false,
      addonlistDisabledAddonIds: [],
    };
    const baseProps: OrganizeViewProps = {
      addons,
      bundles: [],
      folders: [],
      profiles: [],
      collections: [],
      liveDownloads: {},
      loadPriority: initialPriority,
      initialSelection: { kind: 'priority' },
      selectionNonce: 1,
      busy: false,
      onRebuildBundles: noop,
      onCreateBundle: noop,
      onDeleteBundle: noop,
      onToggleBundleLock: noop,
      onCreateFolder: noop,
      onEditFolder: noop,
      onDeleteFolder: noop,
      onManageFolderMembers: noop,
      onMoveFolder: noop,
      onMoveAddonsToFolder: noop,
      onOpenMoveToFolderDialog: noop,
      onToggleFolder: noop,
      onRollRandomFolder: noop,
      onRollAllRandomFolders: noop,
      onTrackCollection: noop,
      onUntrackCollection: noop,
      onDownloadWorkshopItem: noop,
      onImportCollectionToFolder: async () => null,
      onCreateProfile: noop,
      onEditProfile: noop,
      onDeleteProfile: noop,
      onApplyProfile: noop,
      onSaveLoadOrder: vi.fn(async () => true),
      onResetLoadOrder: vi.fn(async () => true),
      onBulkToggle: noop,
      onToggleSingle: noop,
      onSelectAddon: noop,
      onOpenInFileManager: noop,
      onOpenFilterInLibrary: noop,
      onCopy: noop,
    };

    const { rerender } = render(<OrganizeView {...baseProps} />);
    fireEvent.click(screen.getByRole('button', { name: 'Priority rank #3' }));
    const jumpInput = screen.getByRole('textbox', { name: 'Jump to priority rank' });
    fireEvent.change(jumpInput, { target: { value: '1' } });
    fireEvent.keyDown(jumpInput, { key: 'Enter' });
    expect(screen.getByRole('button', { name: 'Save & Apply' })).toBeTruthy();

    rerender(
      <OrganizeView
        {...baseProps}
        loadPriority={{ ...initialPriority, orderedAddonIds: ['ws:2', 'ws:1', 'ws:3'] }}
      />,
    );
    expect(screen.queryByRole('button', { name: 'Save & Apply' })).toBeNull();
    expect(screen.getAllByRole('listitem')[0].textContent).toContain('Beta');
  });

  it('redacts bundle.name in matchesBundleSearch when a mixed bundle has a flagged or hidden member', () => {
    const cleanPart = makeAddon('ws:10', 'Safe Part 1', { workshopId: '10' });
    const sensitivePart = makeAddon('ws:11', 'Secret Spicy Part 2', { workshopId: '11' });
    const bundle: BundleRecord = {
      id: 'b:mixed',
      name: 'Secret Spicy Campaign',
      kind: 'campaign_parts',
      locked: false,
      memberAddonIds: ['ws:10', 'ws:11'],
      maps: [],
    };
    const cleanKey = addonFilterKey(cleanPart.id);
    const sensitiveKey = addonFilterKey(sensitivePart.id);
    const filterCtx = makeFilterCtx({
      verdicts: {
        [cleanKey]: makeFlaggedVerdict(cleanKey, { flagged: false, evaluatedScore: 0.02, textSensitive: false, titleSensitive: false }),
        [sensitiveKey]: makeFlaggedVerdict(sensitiveKey),
      },
      evaluatedRevisions: {
        [cleanKey]: buildAddonRevisionHint(cleanPart),
        [sensitiveKey]: buildAddonRevisionHint(sensitivePart),
      },
    });

    expect(matchesBundleSearch(bundle, [cleanPart], 'spicy', filterCtx, [cleanPart, sensitivePart])).toBe(false);
    expect(matchesBundleSearch(bundle, [cleanPart], 'Safe Part', filterCtx, [cleanPart, sensitivePart])).toBe(true);
  });

  it('does not misclassify gameStatus.state === error as an unhooked running game in setAddonLoadOrder', async () => {
    const report: LoadPriorityApplyReport = {
      orderedCount: 2,
      addonlistSynced: true,
      appliedLive: false,
      requiresRestart: false,
      warnings: [],
    };
    const notify = vi.fn();
    const onLoadOrderSavedWhileUnhooked = vi.fn();
    const { result } = renderHook(() =>
      useOrganizeActions({
        client: { setAddonLoadOrder: vi.fn(async () => report) } as unknown as DesktopClient,
        tRef: { current: ((key: string) => key) as unknown as TranslateFn },
        notify,
        setBusy: vi.fn(),
        setBatchReport: vi.fn(),
        refresh: vi.fn(async () => true),
        getHotplugNotifySeq: () => 0,
        gameStatusRef: {
          current: { ...createDefaultGameInstanceStatus(), state: 'error' as const, pid: null, lastError: 'launch failed' },
        },
        onLoadOrderSavedWhileUnhooked,
      }),
    );

    await act(async () => {
      await result.current.setAddonLoadOrder(['ws:1', 'ws:2']);
    });

    expect(onLoadOrderSavedWhileUnhooked).not.toHaveBeenCalled();
    expect(notify).toHaveBeenCalledWith('priority.toastSavedSynced');
    expect(notify).not.toHaveBeenCalledWith('priority.toastSavedRestartOrHook');
  });
});
