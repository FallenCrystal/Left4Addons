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

function makeAddon(id: string, title: string, opts: Partial<AddonSummary> = {}): AddonSummary {
  return {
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
  };
}

function makeFilterCtx(
  overrides: Partial<ContentFilterContextValue> = {},
): ContentFilterContextValue {
  return {
    filterConfig: {
      ...createDefaultFilterConfig(),
      enabled: true,
      applyToLibrary: true,
      applyToWorkshop: true,
    },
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
  };
}

function makeFlaggedVerdict(
  targetKey: string,
  overrides: Partial<FilterItemVerdict> = {},
): FilterItemVerdict {
  return {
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
  };
}

describe('LoadPriority hardening regressions', () => {
  beforeEach(() => {
    setAppLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('clears unsaved priorityDraftOverride when loadPriority commits an external reorder', () => {
    const a = makeAddon('ws:1', 'Alpha');
    const b = makeAddon('ws:2', 'Beta');
    const c = makeAddon('ws:3', 'Gamma');
    const addons = [a, b, c];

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
      onRebuildBundles: () => {},
      onCreateBundle: () => {},
      onDeleteBundle: () => {},
      onToggleBundleLock: () => {},
      onCreateFolder: () => {},
      onEditFolder: () => {},
      onDeleteFolder: () => {},
      onManageFolderMembers: () => {},
      onMoveFolder: () => {},
      onMoveAddonsToFolder: () => {},
      onOpenMoveToFolderDialog: () => {},
      onToggleFolder: () => {},
      onRollRandomFolder: () => {},
      onRollAllRandomFolders: () => {},
      onTrackCollection: () => {},
      onUntrackCollection: () => {},
      onDownloadWorkshopItem: () => {},
      onImportCollectionToFolder: async () => null,
      onCreateProfile: () => {},
      onEditProfile: () => {},
      onDeleteProfile: () => {},
      onApplyProfile: () => {},
      onSaveLoadOrder: vi.fn(async () => true),
      onResetLoadOrder: vi.fn(async () => true),
      onBulkToggle: () => {},
      onToggleSingle: () => {},
      onSelectAddon: () => {},
      onOpenInFileManager: () => {},
      onOpenFilterInLibrary: () => {},
      onCopy: () => {},
    };

    const { rerender } = render(<OrganizeView {...baseProps} />);

    // Edit rank #3 -> #1 locally to create an unsaved draft (`[ws:3, ws:1, ws:2]`).
    const rank3Btn = screen.getByRole('button', { name: 'Priority rank #3' });
    fireEvent.click(rank3Btn);
    const jumpInput = screen.getByRole('textbox', { name: 'Jump to priority rank' });
    fireEvent.change(jumpInput, { target: { value: '1' } });
    fireEvent.keyDown(jumpInput, { key: 'Enter' });

    // Unsaved draft banner & Save button are visible.
    expect(screen.getByRole('button', { name: 'Save & Apply' })).toBeTruthy();

    // Simulate external commit from AddonDetailSheet boosting Beta (`ws:2`) to #1.
    const externallyCommitted: LoadPriorityState = {
      ...initialPriority,
      orderedAddonIds: ['ws:2', 'ws:1', 'ws:3'],
    };
    rerender(<OrganizeView {...baseProps} loadPriority={externallyCommitted} />);

    // Stale draft must be cleared so the Save bar disappears and Beta is shown at #1.
    expect(screen.queryByRole('button', { name: 'Save & Apply' })).toBeNull();
    const rows = screen.getAllByRole('listitem');
    expect(rows[0].textContent).toContain('Beta');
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
        [cleanKey]: makeFlaggedVerdict(cleanKey, {
          flagged: false,
          evaluatedScore: 0.02,
          textSensitive: false,
          titleSensitive: false,
        }),
        [sensitiveKey]: makeFlaggedVerdict(sensitiveKey),
      },
      evaluatedRevisions: {
        [cleanKey]: buildAddonRevisionHint(cleanPart),
        [sensitiveKey]: buildAddonRevisionHint(sensitivePart),
      },
    });

    // Even when only cleanPart is visible (sensitivePart hidden/omitted), bundle.name must not match.
    expect(
      matchesBundleSearch(bundle, [cleanPart], 'spicy', filterCtx, [cleanPart, sensitivePart]),
    ).toBe(false);
    // Searching for the clean visible member's title still matches.
    expect(
      matchesBundleSearch(bundle, [cleanPart], 'Safe Part', filterCtx, [cleanPart, sensitivePart]),
    ).toBe(true);
  });

  it('does not misclassify gameStatus.state === error as an unhooked running game in setAddonLoadOrder', async () => {
    const report: LoadPriorityApplyReport = {
      orderedCount: 2,
      addonlistSynced: true,
      appliedLive: false,
      requiresRestart: false,
      warnings: [],
    };
    const client = {
      setAddonLoadOrder: vi.fn(async () => report),
    } as unknown as DesktopClient;

    const notify = vi.fn();
    const onLoadOrderSavedWhileUnhooked = vi.fn();
    const gameStatusRef = {
      current: {
        ...createDefaultGameInstanceStatus(),
        state: 'error' as const,
        pid: null,
        lastError: 'launch failed',
      },
    };
    const tRef = {
      current: ((key: string) => key) as unknown as TranslateFn,
    };

    const { result } = renderHook(() =>
      useOrganizeActions({
        client,
        tRef,
        notify,
        setBusy: vi.fn(),
        setBatchReport: vi.fn(),
        refresh: vi.fn(async () => true),
        getHotplugNotifySeq: () => 0,
        gameStatusRef,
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
