import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import {
  type AppConfig,
  type FilterEvaluationTarget,
  type UpsertFilterExclusionRequest,
} from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import {
  createFlaggedVerdict,
  createSafeVerdict,
  emitAct,
  makeEvaluateBatchResponse,
  makeExclusion,
  makeFilterStatus,
  makeSearchResponse,
  makeWorkshopSearchItem,
  mockInvokeMap,
  openOrganize,
  openSettingsSection,
  pressEscape,
  renderAndWait,
  searchWorkshop,
  selectOption,
  setupAppTestHooks,
  setupTauriSnapshot,
  TEST_ISO,
} from './test/appHarness';
import { buildAddonRevisionHint, computeFilterPolicySignature } from './utils/contentFilter';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

function setNumericInput(label: string, value: string, blur = true): HTMLInputElement {
  const input = screen.getByLabelText(label) as HTMLInputElement;
  fireEvent.focus(input);
  fireEvent.change(input, { target: { value } });
  if (blur) fireEvent.blur(input);
  return input;
}

async function waitForEvalSettled(container: HTMLElement): Promise<void> {
  await waitFor(() => expect(container.querySelector('[data-pending-eval="true"]')).toBeNull());
}

describe('Left4Addons v2 — Content filter flows', () => {
  setupAppTestHooks();

  it('tests local stdio command connectivity and starts/stops the local worker in Settings', async () => {
    render(<App />);
    await openSettingsSection('Content Filter');

    const cmdInput = (await screen.findByLabelText('Launch Command (stdio)')) as HTMLInputElement;
    expect(cmdInput.value).toContain('--stdio');

    const cwdInput = screen.getByLabelText('Working Directory (optional)') as HTMLInputElement;
    fireEvent.change(cwdInput, { target: { value: '/tmp/deploy' } });
    expect(await screen.findByRole('button', { name: 'Save' })).toBeTruthy();
    fireEvent.change(cwdInput, { target: { value: '' } });
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Save' })).toBeNull());

    fireEvent.change(cmdInput, { target: { value: 'python /opt/Left4Filters/deploy/l4filter.py --stdio --vision-provider cuda' } });
    fireEvent.click(screen.getByRole('button', { name: 'Test Command (Ping)' }));
    expect(await screen.findByText(/Last ping OK/)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Stop Local Worker' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Start Local Worker' })).toBeTruthy());
    expect((await previewEngine.getLocalFilterStatus()).serviceState).toBe('stopped');

    fireEvent.click(screen.getByRole('button', { name: 'Start Local Worker' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Stop Local Worker' })).toBeTruthy());
    expect((await previewEngine.getLocalFilterStatus()).serviceState).toBe('running');
  });

  it('skips read_cached_image IPC for hide_image and deferred lazy_load exclusions until Load preview is clicked', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter.enabled = true;
      s.config.filter.applyToLibrary = true;
      s.addons[2].localCoverImage = 'yama_lazy_cover.jpg';
      s.addons[3].localCoverImage = 'm4a1_hidden_cover.jpg';
      s.filterExclusions = [
        makeExclusion(s.addons[2].id, 'lazy_load', s.addons[2].contentHash),
        makeExclusion(s.addons[3].id, 'hide_image', s.addons[3].contentHash),
      ];
    });

    const requestedCacheKeys: string[] = [];
    mockInvokeMap(snapshot, {
      read_cached_image: (args) => {
        if (args.cacheKey) requestedCacheKeys.push(String(args.cacheKey));
        return [0xff, 0xd8, 0xff];
      },
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(snapshot.filterPolicySignature ?? '', (args.targets as FilterEvaluationTarget[]) ?? []),
    });

    render(<App />);
    const yamaCard = (await screen.findByRole('button', { name: 'Yama Campaign Remastered' })).closest('article')!;
    const m4Card = screen.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }).closest('article')!;

    expect(yamaCard.querySelector('img')).toBeNull();
    expect(m4Card.querySelector('img')).toBeNull();
    expect(requestedCacheKeys).toEqual([]);

    fireEvent.click(within(yamaCard).getByRole('button', { name: 'Load preview' }));
    await waitFor(() => {
      expect(requestedCacheKeys).toEqual(['yama_lazy_cover.jpg']);
      expect(yamaCard.querySelector('img')).not.toBeNull();
    });
    expect(m4Card.querySelector('img')).toBeNull();
    expect(screen.queryByRole('dialog', { name: 'Yama Campaign Remastered' })).toBeNull();
  });

  it('supports blur_card click-once text reveal while keeping image hidden, and subdivides Workshop detail gallery screenshots', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter = {
        ...s.config.filter,
        enabled: true, applyToWorkshop: true, flaggedAction: 'blur_card', subdivideModalities: true, maxImages: 4,
      };
      s.filterPolicySignature = computeFilterPolicySignature(s.config.filter);
    });
    const policySig = snapshot.filterPolicySignature!;

    mockInvokeMap(snapshot, {
      search_workshop: (args) =>
        previewEngine.searchWorkshop((args.query as Parameters<typeof previewEngine.searchWorkshop>[0]) ?? {}),
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(
          policySig,
          (args.targets as FilterEvaluationTarget[]) ?? [],
          (t) =>
            t.targetKey === 'ws:3410887766'
              ? createFlaggedVerdict(t, {
                  probabilities: { prob: 0.88, goreProb: 0.88, nsfwProb: 0.01, textProb: 0.87, titleProb: 0.87, descriptionProb: 0.87, imageProb: 0.88, perImageProbs: [0.02, 0.88, 0.02] },
                  evaluatedImageIndices: [0, 1, 2],
                  sensitiveImageIndices: [1],
                })
              : createSafeVerdict(t, { evaluatedImageIndices: t.imageSources.map((_, idx) => idx) }),
          0,
        ),
    });

    await renderAndWait(<App />);

    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const card = (await screen.findByText('Crimson Gore Dissolve FX')).closest('article')!;
    expect(card.getAttribute('data-blur-card')).toBe('true');
    expect(card.querySelector('img')).toBeNull();
    expect(card.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);

    fireEvent.click(await within(card).findByRole('button', { name: /Sensitive · Click to show text/ }));
    expect(card.getAttribute('data-blur-card')).toBe('false');
    expect(within(card).getByText('Extreme visceral dismemberment and gore shaders for infected closeups.')).toBeTruthy();
    expect(card.querySelector('img')).toBeNull();

    fireEvent.click(within(card).getByRole('button', { name: 'Inspect' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Crimson Gore Dissolve FX' }));
    expect(sheet.getByText('Extreme visceral dismemberment and gore shaders for infected closeups.')).toBeTruthy();
    expect(sheet.getByAltText('Crimson Gore Dissolve FX').closest('[data-filter-mode="blur"]')).toBeNull();

    const goreBlurWrap = sheet.getByAltText('Crimson Gore Dissolve FX #2').closest('[data-filter-mode="blur"]')!;
    expect(goreBlurWrap).not.toBeNull();
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('true');

    fireEvent.click(sheet.getByRole('button', { name: 'Show image' }));
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('false');
    fireEvent.click(sheet.getByRole('button', { name: 'Blur image' }));
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('true');
    expect(sheet.getByAltText('Crimson Gore Dissolve FX #3').closest('[data-filter-mode="blur"]')).toBeNull();
  });

  it('manages fingerprint-bound exclusions across updates, hide_text masking, and sandbox testing', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.collapseCampaignBundles = false;
      s.config.filter = { ...s.config.filter, enabled: true, applyToLibrary: true };
      s.filterPolicySignature = computeFilterPolicySignature(s.config.filter);
    });
    const policySig = snapshot.filterPolicySignature!;

    mockInvokeMap(() => snapshot, {
      upsert_filter_exclusion: (args) => {
        const req = args.request as UpsertFilterExclusionRequest;
        const addon = snapshot.addons.find((a) => a.id === req.addonId)!;
        const idx = snapshot.filterExclusions.findIndex((e) => e.addonId === req.addonId);
        const existing = snapshot.filterExclusions[idx];
        const bindFingerprint = req.bindFingerprint ?? existing?.bindFingerprint ?? false;
        const boundFingerprint = req.bindFingerprint === undefined ? existing?.boundFingerprint : req.bindFingerprint ? addon.contentHash : undefined;
        const next = makeExclusion(req.addonId, req.displayLevel, addon.contentHash, {
          bindFingerprint, boundFingerprint,
          fingerprintValid: !bindFingerprint || boundFingerprint === addon.contentHash,
          createdAt: existing?.createdAt ?? TEST_ISO,
        });
        if (idx >= 0) snapshot.filterExclusions[idx] = next;
        else snapshot.filterExclusions.unshift(next);
        return structuredClone(snapshot);
      },
      resolve_reconcile_issue: (args) => {
        snapshot.openIssues = snapshot.openIssues.filter((i) => i.id !== String(args.issueId));
        snapshot.addons[0].contentHash = 'adopted_workshop_hash_9999';
        for (const excl of snapshot.filterExclusions) {
          if (excl.addonId === snapshot.addons[0].id) {
            excl.currentFingerprint = snapshot.addons[0].contentHash;
            excl.fingerprintValid = !excl.bindFingerprint || excl.boundFingerprint === excl.currentFingerprint;
          }
        }
        return structuredClone(snapshot);
      },
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(
          policySig,
          (args.targets as FilterEvaluationTarget[]) ?? [],
          (t) =>
            t.targetKey.startsWith('sandbox:')
              ? createFlaggedVerdict(t, {
                  evaluatedScore: 0.89,
                  probabilities: { prob: 0.89, goreProb: 0.01, nsfwProb: 0.89 },
                  descriptionSensitive: false,
                  imageSensitive: false,
                  evaluatedImageIndices: t.imageSources.map((_, idx) => idx),
                  sensitiveImageIndices: [],
                })
              : createSafeVerdict(t, { evaluatedImageIndices: t.imageSources.map((_, idx) => idx) }),
          0,
        ),
    });

    const { container } = await renderAndWait(<App />);
    await waitForEvalSettled(container);
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const detailSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });

    selectOption('Display Level When Excluded', 'Hide Images & Text', detailSheet);
    fireEvent.click(within(detailSheet).getByRole('button', { name: 'Add Exclusion' }));

    expect((await screen.findAllByText('Sensitive title hidden · #2814104912')).length).toBeGreaterThanOrEqual(2);
    expect(within(detailSheet).getByText('Raw metadata masked by Hide Text exclusion level')).toBeTruthy();
    pressEscape();

    fireEvent.click(screen.getByRole('button', { name: /Reconcile/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Overwrite with Workshop' }));
    const reconcileConfirm = await screen.findByRole('dialog', { name: 'Confirm File Action' });
    fireEvent.click(within(reconcileConfirm).getByRole('button', { name: 'Overwrite with Workshop' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Confirm File Action' })).toBeNull());

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    expect(await screen.findByText('Exclusion hash expired')).toBeTruthy();
    await waitForEvalSettled(container);

    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const invalidatedSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(within(invalidatedSheet).getByText('Addon fingerprint changed — this exclusion is invalidated')).toBeTruthy();
    fireEvent.click(within(invalidatedSheet).getByRole('button', { name: 'Rebind Current Fingerprint' }));
    expect((await screen.findAllByText('Sensitive title hidden · #2814104912')).length).toBeGreaterThanOrEqual(2);
    pressEscape();

    await openSettingsSection('Content Filter');
    await screen.findByText('Local Command Runner (Left4Filters stdio)');
    expect(container.querySelectorAll('select').length).toBe(0);
    expect(container.querySelectorAll('[title]').length).toBe(0);

    fireEvent.change(screen.getByLabelText('Sample Title'), { target: { value: 'Explicit R18 Bikini Mod' } });
    fireEvent.click(screen.getByRole('button', { name: 'Run Test' }));
    expect(await screen.findByText('Verdict: Flagged')).toBeTruthy();
  });

  it('enforces Library exclusions with filter disabled, filters collapsed bundle.coverImage, and preserves decimal/negative typing in FilterSettingsSection', async () => {
    const explicitCoverSvg =
      'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23991111"/></svg>';
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter.enabled = false;
      s.config.filter.applyToLibrary = false;
      s.config.collapseCampaignBundles = true;
      s.addons[0].coverImage = explicitCoverSvg;
      s.bundles[0].coverImage = explicitCoverSvg;
      s.filterExclusions = [
        makeExclusion('ws:2814104912', 'hide_image', s.addons[0].contentHash),
        makeExclusion('ws:3120481120', 'hide_text', s.addons[3].contentHash),
      ];
    });

    mockInvokeMap(snapshot, {
      evaluate_filter_items: { policySignature: snapshot.filterPolicySignature ?? '', items: [] },
      get_local_filter_status: makeFilterStatus({ configured: false }),
    });

    await renderAndWait(<App />);
    expect(screen.getByText('Chernobyl: Chapter One').closest('article')!.querySelector('img')).toBeNull();
    expect(screen.queryByText('Tactical M4A1 SOPMOD')).toBeNull();
    expect(screen.getByText('Sensitive title hidden · #3120481120')).toBeTruthy();

    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: 'SOPMOD' } });
    expect(screen.queryByText('Sensitive title hidden · #3120481120')).toBeNull();
    fireEvent.change(searchInput, { target: { value: '3120481120' } });
    expect(screen.getByText('Sensitive title hidden · #3120481120')).toBeTruthy();

    await openSettingsSection('Content Filter');
    const flagInput = (await screen.findByLabelText('Direct Flag Threshold (0–1)')) as HTMLInputElement;
    for (const val of ['', '0.', '0.5', '9.5']) {
      setNumericInput('Direct Flag Threshold (0–1)', val, false);
      expect(flagInput.value).toBe(val);
    }
    fireEvent.blur(flagInput);
    expect(flagInput.value).toBe('1');

    const maxImagesInput = setNumericInput('Max Images per Item (1–8)', '99');
    expect(maxImagesInput.value).toBe('8');

    const cmdInput = screen.getByLabelText('Launch Command (stdio)') as HTMLInputElement;
    const localSection = within(cmdInput.closest('section')!);
    fireEvent.change(cmdInput, { target: { value: '   ' } });
    const pingBtn = localSection.getByRole('button', { name: 'Test Command (Ping)' }) as HTMLButtonElement;
    const startBtn = localSection.getByRole('button', { name: 'Start Local Worker' }) as HTMLButtonElement;
    expect(pingBtn.disabled).toBe(true);
    expect(startBtn.disabled).toBe(true);

    fireEvent.change(cmdInput, { target: { value: 'python l4filter.py --stdio' } });
    await waitFor(() => {
      expect(pingBtn.disabled).toBe(false);
      expect(startBtn.disabled).toBe(false);
    });
  });

  it('shows evaluation progress, logs failed and incomplete checks, and rechecks them from settings', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.collapseCampaignBundles = false;
      s.config.filter.enabled = true;
      s.config.filter.applyToLibrary = true;
      s.config.filter.flaggedAction = 'blur_card';
      const canonicalSig = computeFilterPolicySignature(s.config.filter);
      expect(canonicalSig).toMatch(/^pol_[0-9a-f]{32}$/);
      s.filterPolicySignature = canonicalSig;

      const templateAddon = s.addons[3];
      for (let idx = 0; idx < 5; idx += 1) {
        const wid = `990000${idx}`;
        s.addons.push({
          ...structuredClone(templateAddon),
          id: `ws:${wid}`, workshopId: wid,
          title: `Extra Safe Addon ${idx}`, addonTitle: `Extra Safe Addon ${idx}`, workshopTitle: `Extra Safe Addon ${idx}`,
          contentHash: `hash_extra_${idx}`,
        });
      }
      s.cachedFilterVerdicts = [
        createSafeVerdict({ targetKey: 'addon:ws:2814104912', revisionHint: 'stale_outdated_revision_000' }),
        createSafeVerdict({ targetKey: 'addon:ws:2814105100', revisionHint: buildAddonRevisionHint(s.addons[1]) }),
      ];
    });
    const canonicalSig = snapshot.filterPolicySignature!;
    let inFlightEvalCount = 0;
    let maxObservedConcurrency = 0;
    let evalRound = 0;
    const evaluatedTargetBatches: string[][] = [];
    let releaseSlowCard: (() => void) | null = null;
    const expectedFirstPassCount = snapshot.addons.length - 1;

    mockInvokeMap(() => snapshot, {
      save_config: (args) => { snapshot.config = structuredClone(args.config as AppConfig); return snapshot.config; },
      get_local_filter_status: { env: { gitAvailable: true, pythonAvailable: true, venvAvailable: true }, deployed: false, serviceState: 'stopped', updateAvailable: false, recentCommits: [] },
      evaluate_filter_items: async (args) => {
        const targets = (args.targets as FilterEvaluationTarget[]) ?? [];
        evaluatedTargetBatches.push(targets.map((t) => t.targetKey));
        inFlightEvalCount += 1;
        maxObservedConcurrency = Math.max(maxObservedConcurrency, inFlightEvalCount);
        if (evalRound === 0 && targets.some((t) => t.targetKey === 'addon:ws:2814104912')) {
          await new Promise<void>((r) => { releaseSlowCard = r; });
        }
        inFlightEvalCount -= 1;
        return {
          policySignature: canonicalSig,
          items: targets.map((t) => {
            if (evalRound === 0 && t.targetKey === 'addon:ws:2814104912') {
              return {
                targetKey: t.targetKey, status: 'completed' as const, complete: false,
                verdict: createFlaggedVerdict(t, {
                  evaluatedScore: 0.93, probabilities: { prob: 0.93, goreProb: 0.01, nsfwProb: 0.92 },
                  textSensitive: false, titleSensitive: false, descriptionSensitive: false, imageSensitive: false,
                  evaluatedImageIndices: [], sensitiveImageIndices: [], complete: false,
                }),
              };
            }
            if (evalRound === 0 && t.targetKey === 'addon:ws:3011942811') {
              return { targetKey: t.targetKey, status: 'failed' as const, error: 'Preview image fetch failed' };
            }
            return { targetKey: t.targetKey, status: 'completed' as const, complete: true, verdict: createSafeVerdict(t) };
          }),
        };
      },
    });

    render(<App />);
    await waitFor(() => {
      expect(releaseSlowCard).not.toBeNull();
      expect(evaluatedTargetBatches.length).toBe(expectedFirstPassCount);
    });
    expect(evaluatedTargetBatches.every((b) => b.length === 1)).toBe(true);
    expect(maxObservedConcurrency).toBeLessThanOrEqual(4);
    const pendingCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
    expect(within(pendingCard).getByRole('progressbar', { name: 'Evaluating content safety…' })).toBeTruthy();
    expect(within(pendingCard).queryByText('Evaluating content safety…')).toBeNull();
    expect(screen.getByText('Tactical M4A1 SOPMOD').closest('article')!.getAttribute('data-blur-card')).toBe('false');

    await act(async () => releaseSlowCard?.());
    await waitFor(() => {
      const chernobylCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
      expect(within(chernobylCard).getByRole('button', { name: 'Content check failed · Show text' })).toBeTruthy();
    });

    const allFirstPassTargets = evaluatedTargetBatches.flat();
    expect(allFirstPassTargets).toContain('addon:ws:2814104912');
    expect(allFirstPassTargets).not.toContain('addon:ws:2814105100');

    for (const title of ['Chernobyl: Chapter One', 'Yama Campaign Remastered']) {
      const card = screen.getByText(title).closest('article')!;
      expect(within(card).getByRole('button', { name: 'Content check failed · Show text' })).toBeTruthy();
      expect(within(card).queryByRole('button', { name: /Sensitive/ })).toBeNull();
      expect(card.querySelector('img')).toBeNull();
    }
    expect(screen.queryByRole('button', { name: /Retry|Recheck failed items/ })).toBeNull();

    await openSettingsSection('Content Filter');
    const displaySelect = screen.getByRole('combobox', { name: 'Display After a Failed Check' });
    expect(displaySelect.textContent).toBe('Show Failure Notice');
    selectOption('Display After a Failed Check', 'Use Sensitive Content Display');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(snapshot.config.filter.failureDisplay).toBe('as_flagged'));

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    const sensitiveCard = screen.getByText('Yama Campaign Remastered').closest('article')!;
    expect(within(sensitiveCard).getByRole('button', { name: 'Sensitive · Click to show text' })).toBeTruthy();
    expect(evaluatedTargetBatches).toHaveLength(expectedFirstPassCount);

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(screen.getByText('Filter Logs'));
    expect(screen.getByText('Preview image fetch failed')).toBeTruthy();
    expect(screen.getByText('Some preview images could not be loaded for safety evaluation')).toBeTruthy();
    evalRound = 1;
    fireEvent.click(screen.getByRole('button', { name: 'Recheck failed items' }));

    await waitFor(() => {
      expect(evaluatedTargetBatches.length).toBe(expectedFirstPassCount + 2);
      expect(screen.queryByRole('button', { name: 'Recheck failed items' })).toBeNull();
    });
    expect(evaluatedTargetBatches.slice(expectedFirstPassCount).flat().sort()).toEqual(['addon:ws:2814104912', 'addon:ws:3011942811']);
    expect(screen.getByText('Preview image fetch failed')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    await waitFor(() => {
      for (const title of ['Chernobyl: Chapter One', 'Yama Campaign Remastered']) {
        expect(screen.getByText(title).closest('article')?.getAttribute('data-blur-card')).toBe('false');
      }
    });

    emitAct({
      type: 'filter_verdicts_updated',
      policySignature: canonicalSig,
      verdicts: [createFlaggedVerdict(
        { targetKey: 'addon:ws:3120481120', revisionHint: buildAddonRevisionHint(snapshot.addons[3]) },
        { evaluatedScore: 0.93, probabilities: { prob: 0.93, goreProb: 0.92, nsfwProb: 0.01 }, descriptionSensitive: false, evaluatedImageIndices: [], sensitiveImageIndices: [], evaluatedAt: '2026-11-26T00:01:00Z' },
      )],
    });
    expect(screen.getByText('Tactical M4A1 SOPMOD').closest('article')!.getAttribute('data-blur-card')).toBe('true');
  });

  it('preserves newly saved enabled state and thresholds when deploying local filter from dirty settings', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter.enabled = false;
      s.config.filter.flagThreshold = 0.72;
    });
    const savedConfigs: AppConfig[] = [];

    mockInvokeMap(() => snapshot, {
      save_config: (args) => {
        const cloned = structuredClone(args.config as AppConfig);
        savedConfigs.push(cloned);
        snapshot.config = cloned;
        return cloned;
      },
      start_local_filter_service: makeFilterStatus({
        serviceState: 'running', runningPid: 12345, modelName: 'Left4FiltersModel',
        modelVersion: '1.1.0', visionProvider: 'CPUExecutionProvider', stageMessage: 'Local filter worker running',
      }),
      get_local_filter_status: makeFilterStatus(),
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(computeFilterPolicySignature(snapshot.config.filter), (args.targets as FilterEvaluationTarget[]) ?? []),
    });

    await renderAndWait(<App />);
    await openSettingsSection('Content Filter');

    const enableSwitch = await screen.findByRole('switch', { name: 'Enable Sensitive Content Filter' });
    expect(enableSwitch.getAttribute('aria-checked')).toBe('false');
    fireEvent.click(enableSwitch);
    setNumericInput('Direct Flag Threshold (0–1)', '0.55');

    fireEvent.click(await screen.findByRole('button', { name: 'Start Local Worker' }));
    await screen.findByText('Local filter worker running');
    expect(savedConfigs.length).toBeGreaterThanOrEqual(1);
    expect(savedConfigs[0].filter.enabled).toBe(true);
    expect(savedConfigs[0].filter.flagThreshold).toBe(0.55);
    expect(screen.getByRole('switch', { name: 'Enable Sensitive Content Filter' }).getAttribute('aria-checked')).toBe('true');
    expect((screen.getByLabelText('Direct Flag Threshold (0–1)') as HTMLInputElement).value).toBe('0.55');
  });

  it('omits hidden-member bundle.coverImage on UI cards and includes hiddenCard addon changes in PresetDetailPane and BundleInspectorSheet with redacted names', async () => {
    const hiddenMemberCover =
      'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23ff00aa"/></svg>';
    const initial = await setupTauriSnapshot((s) => {
      s.addons[0].coverImage = undefined;
      s.addons[0].localCoverImage = undefined;
      Object.assign(s.addons[1], {
        title: 'Explicit R18 Bikini Assets Pack', addonTitle: 'Explicit R18 Bikini Assets Pack',
        workshopTitle: 'Explicit R18 Bikini Assets Pack', enabled: false, coverImage: hiddenMemberCover,
      });
      s.bundles[0].coverImage = hiddenMemberCover;
      const enabledLoading = s.addons.filter((a) => a.installState === 'installed' && a.primaryDir === 'loading' && a.enabled).map((a) => a.id);
      s.profiles = [{ id: 'prof-hidden-diff', name: 'Hidden Diff Loadout', description: 'Toggles a hidden addon on disk', enabledAddonIds: ['ws:2814105100', ...enabledLoading] }];
      s.config.collapseCampaignBundles = true;
      s.config.filter = { ...s.config.filter, enabled: true, applyToLibrary: true, flaggedAction: 'hide_card' };
      s.filterPolicySignature = computeFilterPolicySignature(s.config.filter);
    });
    const sig = initial.filterPolicySignature!;

    mockInvokeMap(initial, {
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(sig, (args.targets as FilterEvaluationTarget[]) ?? [], (t) =>
          t.targetKey === 'addon:ws:2814105100'
            ? createFlaggedVerdict(t, { evaluatedScore: 0.94, probabilities: { prob: 0.94, goreProb: 0.01, nsfwProb: 0.94 }, descriptionSensitive: false })
            : createSafeVerdict(t),
        ),
    });

    const { container } = await renderAndWait(<App />);
    const bundleTitle = screen.getByText('Chernobyl: Chapter One');
    await waitForEvalSettled(container);
    expect(bundleTitle.closest('article')!.querySelector('img')).toBeNull();

    const { treeNav, content } = await openOrganize(/Bundles/);
    expect((await screen.findAllByText('Chernobyl: Chapter One'))[0].closest('article')!.querySelector('img')).toBeNull();

    fireEvent.click(treeNav.getByRole('button', { name: /Hidden Diff Loadout/ }));
    expect(await content.findByText('Hidden Diff Loadout')).toBeTruthy();
    expect(content.queryByText('Already matches current state')).toBeNull();
    expect(content.getAllByText('Enable +1').length).toBeGreaterThanOrEqual(1);
    expect(content.getAllByText('Sensitive title hidden · #2814105100').length).toBeGreaterThanOrEqual(1);
    expect(content.queryByText('Explicit R18 Bikini Assets Pack')).toBeNull();
  });

  it('preserves invalidated exclusion bindings on display-level change, and redacts download/update task titles and toasts', async () => {
    const initial = await setupTauriSnapshot((s) => {
      const targetAddon = {
        ...s.addons[0],
        id: 'ws:2814199999', workshopId: '2814199999',
        title: 'Top Secret Sensitive Addon', workshopTitle: 'Top Secret Sensitive Addon', addonTitle: 'Top Secret Sensitive Addon',
        installState: 'installed' as const, updateAvailable: true, contentHash: 'hash-v2-changed',
      };
      s.addons = [targetAddon];
      s.bundles = [];
      s.filterExclusions = [makeExclusion(targetAddon.id, 'hide_text', undefined, { boundFingerprint: 'hash-v1-original', fingerprintValid: false })];
      s.config.filter = { ...s.config.filter, enabled: true, applyToLibrary: true, flaggedAction: 'blur_card' };
      s.cachedFilterVerdicts = [
        createFlaggedVerdict(`addon:${targetAddon.id}`, { evaluatedScore: 0.95, probabilities: { prob: 0.95, goreProb: 0.01, nsfwProb: 0.95 }, descriptionSensitive: false }),
      ];
    });
    const targetAddon = initial.addons[0];
    const upsertCalls: Array<Record<string, unknown>> = [];
    const updateCalls: Array<Record<string, unknown>> = [];

    mockInvokeMap(initial, {
      get_local_filter_status: { deployed: false, serviceState: 'not_deployed', env: { gitAvailable: true, pythonAvailable: true, venvAvailable: true }, updateAvailable: false, recentCommits: [] },
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(
          initial.filterPolicySignature ?? 'pol_test',
          (args.targets as FilterEvaluationTarget[]) ?? [],
          (t) => ({ ...initial.cachedFilterVerdicts![0], targetKey: t.targetKey, revisionHint: t.revisionHint }),
          0,
        ),
      upsert_filter_exclusion: (args) => { upsertCalls.push((args.request as Record<string, unknown>) ?? {}); return initial; },
      update_workshop_item: (args) => { updateCalls.push(args); return targetAddon; },
    });

    render(<App />);
    await openSettingsSection('Content Filter');

    await screen.findByRole('combobox', { name: 'Display Level When Excluded' });
    selectOption('Display Level When Excluded', /Blur/);
    await waitFor(() => expect(upsertCalls.length).toBe(1));
    expect(upsertCalls[0]).toEqual({ addonId: targetAddon.id, displayLevel: 'blur_image', note: undefined });
    expect('bindFingerprint' in upsertCalls[0]).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: /#2814199999/ }));
    const sheet = await screen.findByRole('dialog');
    fireEvent.click(within(sheet).getByRole('button', { name: 'Update' }));

    await waitFor(() => expect(updateCalls.length).toBe(1));
    expect(updateCalls[0].titleHint).toBeUndefined();
    await waitFor(() => expect(screen.getByText('Updated · Sensitive title hidden · #2814199999')).toBeTruthy());
    expect(screen.queryByText(/Updated · Top Secret Sensitive Addon/)).toBeNull();
  });

  it('saves only filter config on Start Local Worker without flushing unsaved path edits and shields pending Direct Inspect text in WorkshopView', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter.enabled = true;
      s.config.filter.applyToWorkshop = true;
      s.config.filter.flaggedAction = 'blur_card';
    });
    const saveCalls: Array<{ config: AppConfig }> = [];
    let scanCalls = 0;

    mockInvokeMap(() => snapshot, {
      scan_workspace: () => { scanCalls += 1; return snapshot; },
      save_config: (args) => {
        const nextCfg = args.config as AppConfig;
        saveCalls.push({ config: structuredClone(nextCfg) });
        snapshot.config = structuredClone(nextCfg);
        return snapshot.config;
      },
      start_local_filter_service: makeFilterStatus({
        serviceState: 'running', runningPid: 4242, modelName: 'Left4FiltersModel',
        modelVersion: '1.1.0', visionProvider: 'CPUExecutionProvider', stageMessage: 'Running', cacheGeneration: 5,
      }),
      get_local_filter_status: makeFilterStatus(),
      search_workshop: (args) => {
        const q = (args.query as { query?: string } | undefined)?.query;
        return makeSearchResponse(
          q === '99887766'
            ? [makeWorkshopSearchItem({ workshopId: '99887766', title: 'Unverified Explicit Mod Title', description: 'Unverified Explicit Description Body', creatorName: 'SecretAuthorName', tags: ['Survivors'] })]
            : [],
        );
      },
      evaluate_filter_items: (args) => {
        const targets = (args.targets as FilterEvaluationTarget[]) ?? [];
        if (targets.some((t) => t.targetKey === 'ws:99887766')) return new Promise(() => {});
        return makeEvaluateBatchResponse(snapshot.filterPolicySignature ?? 'pol_test', targets, undefined, 0);
      },
    });

    await renderAndWait(<App />);

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    const loadingInput = (await screen.findByLabelText('Manual Addons Directory (addons)')) as HTMLInputElement;
    const originalLoadingDir = loadingInput.value;
    fireEvent.change(loadingInput, { target: { value: '/tmp/unsaved-custom-loading-dir' } });

    fireEvent.click(screen.getByRole('button', { name: 'Content Filter' }));
    await screen.findByLabelText('Direct Flag Threshold (0–1)');
    setNumericInput('Direct Flag Threshold (0–1)', '0.61');

    const scanCallsBeforeStart = scanCalls;
    fireEvent.click(await screen.findByRole('button', { name: 'Start Local Worker' }));
    await waitFor(() => expect(saveCalls.length).toBe(1));
    expect(saveCalls[0].config.filter.flagThreshold).toBe(0.61);
    expect(saveCalls[0].config.loadingDir).toBe(originalLoadingDir);
    expect(scanCalls).toBe(scanCallsBeforeStart);

    fireEvent.click(screen.getByRole('button', { name: 'Paths' }));
    expect(((await screen.findByLabelText('Manual Addons Directory (addons)')) as HTMLInputElement).value).toBe('/tmp/unsaved-custom-loading-dir');

    await searchWorkshop('99887766');
    const card = (await screen.findByText('Unverified Explicit Mod Title')).closest('article')!;
    expect(card.getAttribute('data-blur-card')).toBe('true');
    expect(card.getAttribute('data-pending-eval')).toBe('true');
    expect(card.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);
    expect(card.querySelector('.l4a-blur-card-inner')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.queryByRole('button', { name: 'Unverified Explicit Mod Title' })).toBeNull();
    expect(within(card).queryByText('Unverified Explicit Description Body')).toBeNull();
    expect(within(card).queryByRole('button', { name: /show text/i })).toBeNull();
  });

  it.each([
    ['notice', 'Content check failed · Show text'],
    ['as_flagged', 'Sensitive · Click to show text'],
  ] as const)('reveals Workshop ID search result text after a partial check (%s)', async (failureDisplay, revealLabel) => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter = { ...s.config.filter, enabled: true, applyToLibrary: false, applyToWorkshop: true, flaggedAction: 'blur_card', failureDisplay };
      s.filterPolicySignature = computeFilterPolicySignature(s.config.filter);
    });
    const policySig = snapshot.filterPolicySignature!;
    const workshopId = '66778899';
    const title = 'Direct Inspect Preview';
    const description = 'Description for the directly inspected item';

    mockInvokeMap(snapshot, {
      search_workshop: (args) =>
        makeSearchResponse(
          (args.query as { query?: string } | undefined)?.query === workshopId
            ? [makeWorkshopSearchItem({ workshopId, title, description, previewUrl: 'https://example.test/gore-cover.jpg', previews: [{ previewType: 0, url: 'error://gallery-unavailable' }] })]
            : [],
        ),
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(
          policySig,
          (args.targets as FilterEvaluationTarget[]) ?? [],
          (t) => createFlaggedVerdict(t, {
            evaluatedScore: 0.87, probabilities: { prob: 0.87, goreProb: 0.87, nsfwProb: 0.01 },
            textSensitive: false, titleSensitive: false, descriptionSensitive: false, complete: false,
          }),
          0,
        ),
    });

    await renderAndWait(<App />);
    await searchWorkshop(workshopId);

    const reveal = await screen.findByRole('button', { name: revealLabel });
    const card = reveal.closest('article')!;
    expect(card.getAttribute('data-blur-card')).toBe('true');
    expect(card.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);
    expect(screen.queryByRole('button', { name: title })).toBeNull();
    expect(screen.queryByText(description)).toBeNull();

    fireEvent.click(reveal);
    expect(card.getAttribute('data-blur-card')).toBe('false');
    expect(screen.getByRole('button', { name: title })).toBeTruthy();
    expect(screen.getByText(description)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Inspect' }));
    const sheet = within(await screen.findByRole('dialog'));
    expect(sheet.getByRole('heading', { name: title })).toBeTruthy();
    expect(sheet.getByText(description)).toBeTruthy();
    expect(sheet.getByAltText(title).closest('[data-blurred="true"]')).toBeTruthy();
  });

  it('shields flagged Workshop URL search text until explicitly revealed and redacts AddonPicker author under blur_card', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.collapseCampaignBundles = false;
      s.config.filter = { ...s.config.filter, enabled: true, applyToLibrary: true, applyToWorkshop: true, flaggedAction: 'blur_card' };
      s.addons[3].author = 'HiddenPickerAuthor';
      s.filterPolicySignature = computeFilterPolicySignature(s.config.filter);
    });
    const sig = snapshot.filterPolicySignature!;

    mockInvokeMap(snapshot, {
      search_workshop: (args) =>
        makeSearchResponse(
          (args.query as { query?: string } | undefined)?.query?.includes('66778899')
            ? [makeWorkshopSearchItem({ workshopId: '66778899', title: 'Explicit Flagged Direct Mod', description: 'Explicit Flagged Direct Description', creatorName: 'ExplicitCreator', tags: ['ExplicitTag'] })]
            : [],
        ),
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(
          sig,
          (args.targets as FilterEvaluationTarget[]) ?? [],
          (t) =>
            t.targetKey === 'ws:66778899' || t.targetKey === `addon:${snapshot.addons[3].id}`
              ? createFlaggedVerdict(t, { evaluatedScore: 0.96, probabilities: { prob: 0.96, goreProb: 0.01, nsfwProb: 0.96 }, evaluatedImageIndices: [], sensitiveImageIndices: [] })
              : createSafeVerdict(t),
          0,
        ),
    });

    const { container } = await renderAndWait(<App />);
    await waitForEvalSettled(container);

    const { treeNav } = await openOrganize();
    fireEvent.contextMenu(treeNav.getByRole('button', { name: /Campaigns/ }));
    fireEvent.click(within(await screen.findByRole('menu', { name: 'Campaigns' })).getByRole('menuitem', { name: 'Add Addons' }));
    const membersDialog = await screen.findByRole('dialog', { name: /Campaigns · Add Addons/ });
    expect(within(membersDialog).queryByText('HiddenPickerAuthor')).toBeNull();
    pressEscape();

    await searchWorkshop('https://steamcommunity.com/sharedfiles/filedetails/?id=66778899');
    const revealBtn = await screen.findByRole('button', { name: /Sensitive · Click to show text/ });
    const flaggedCard = revealBtn.closest('article')!;
    expect(flaggedCard.getAttribute('data-blur-card')).toBe('true');
    expect(flaggedCard.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);
    expect(screen.queryByRole('button', { name: 'Explicit Flagged Direct Mod' })).toBeNull();
    expect(screen.queryByText('Explicit Flagged Direct Description')).toBeNull();

    fireEvent.click(revealBtn);
    expect(flaggedCard.getAttribute('data-blur-card')).toBe('false');
    expect(screen.getByRole('button', { name: 'Explicit Flagged Direct Mod' })).toBeTruthy();
    expect(screen.getByText('ExplicitCreator')).toBeTruthy();
    expect(screen.getByText('Explicit Flagged Direct Description')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Inspect' }));
    const sheet = within(await screen.findByRole('dialog'));
    expect(sheet.getByText('Explicit Flagged Direct Mod')).toBeTruthy();
    expect(sheet.getByText('ExplicitCreator')).toBeTruthy();
    expect(sheet.getByText('Explicit Flagged Direct Description')).toBeTruthy();
  });

  it('prevents collapsed campaign bundle search from leaking a redacted member bundle.name while still matching map IDs', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.collapseCampaignBundles = true;
      s.filterExclusions = [makeExclusion('ws:2814104912', 'hide_text', s.addons[0].contentHash)];
    });
    mockInvokeMap(snapshot);

    render(<App />);
    await screen.findByText('Sensitive title hidden · #2814104912');
    expect(screen.queryByText('Chernobyl: Chapter One')).toBeNull();

    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: 'Chapter One' } });
    expect(screen.queryByText('Sensitive title hidden · #2814104912')).toBeNull();

    fireEvent.change(searchInput, { target: { value: 'l4d2_chernobyl_01' } });
    expect(screen.getByText('Sensitive title hidden · #2814104912')).toBeTruthy();
  });

  it('redacts contentTags on hidden cards and keeps revealed hidden card tags searchable and filterable', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter = { ...s.config.filter, enabled: true, applyToLibrary: true, flaggedAction: 'hide_card', subdivideModalities: true };
      s.filterPolicySignature = computeFilterPolicySignature(s.config.filter);
    });
    const target = snapshot.addons.find((a) => a.title === 'Tactical M4A1 SOPMOD')!;
    const policySignature = snapshot.filterPolicySignature!;
    const evaluatedAt = new Date().toISOString();

    mockInvokeMap(snapshot, {
      evaluate_filter_items: (args) =>
        makeEvaluateBatchResponse(
          policySignature,
          (args.targets as FilterEvaluationTarget[]) ?? [],
          (t) =>
            t.targetKey === `addon:${target.id}`
              ? createFlaggedVerdict(t, {
                  evaluatedScore: 0.94, probabilities: { prob: 0.94, goreProb: 0.01, nsfwProb: 0.94 },
                  textSensitive: false, titleSensitive: false, descriptionSensitive: false, evaluatedAt,
                })
              : createSafeVerdict(t, { evaluatedAt }),
          0,
        ),
    });

    render(<App />);
    const workspace = within(screen.getByRole('main'));
    expect(await workspace.findByText('Local Custom Soundboard')).toBeTruthy();

    await waitFor(() => expect(workspace.queryByText('Tactical M4A1 SOPMOD')).toBeNull());
    fireEvent.click(workspace.getByRole('combobox', { name: 'Content' }));
    const listbox = within(await screen.findByRole('listbox'));
    expect(listbox.queryByText('Pump Shotgun')).toBeNull();
    expect(listbox.queryByText('Silenced SMG')).toBeNull();
    expect(listbox.getByText('Rochelle')).toBeTruthy();
    pressEscape();

    const searchInput = workspace.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: '木喷' } });
    expect(workspace.queryByText('Tactical M4A1 SOPMOD')).toBeNull();
    expect(workspace.queryByText(/filtered/i)).toBeNull();
    fireEvent.change(searchInput, { target: { value: '' } });

    fireEvent.click(await workspace.findByRole('button', { name: /1 filtered/i }));
    fireEvent.click(await workspace.findByRole('button', { name: /click to show text/i }));
    expect(await workspace.findByText('Tactical M4A1 SOPMOD')).toBeTruthy();

    fireEvent.change(searchInput, { target: { value: '木喷' } });
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    fireEvent.change(searchInput, { target: { value: '' } });

    fireEvent.click(workspace.getByRole('button', { name: 'Filter by tag: Pump Shotgun' }));
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();

    fireEvent.click(workspace.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }));
    const detailSheet = within(await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' }));
    expect(detailSheet.getByText('Pump Shotgun')).toBeTruthy();
    expect(detailSheet.queryByRole('button', { name: 'Filter by tag: Pump Shotgun' })).toBeNull();
  });
});
