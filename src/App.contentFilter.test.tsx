import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import {
  createDefaultGameInstanceStatus,
  type AppConfig,
  type FilterEvaluationTarget,
  type UpsertFilterExclusionRequest,
} from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import { emitCoreEvent, invokeMock, setTauriMode, setupAppTestHooks } from './test/appHarness';
import { buildAddonRevisionHint, computeFilterPolicySignature } from './utils/contentFilter';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Content filter flows', () => {
  setupAppTestHooks();

  it('tests local stdio command connectivity and starts/stops the local worker in Settings', async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const cmdInput = (await screen.findByLabelText('Launch Command (stdio)')) as HTMLInputElement;
    expect(cmdInput.value).toContain('--stdio');

    // Typing into Working Directory and clearing it back must not leave the Save Bar stuck dirty.
    const cwdInput = screen.getByLabelText('Working Directory (optional)') as HTMLInputElement;
    fireEvent.change(cwdInput, { target: { value: '/tmp/deploy' } });
    expect(await screen.findByRole('button', { name: 'Save' })).toBeTruthy();
    fireEvent.change(cwdInput, { target: { value: '' } });
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Save' })).toBeNull());

    fireEvent.change(cmdInput, {
      target: { value: 'python /opt/Left4Filters/deploy/l4filter.py --stdio --vision-provider cuda' },
    });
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
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToLibrary = true;
    snapshot.addons[2].localCoverImage = 'yama_lazy_cover.jpg';
    snapshot.addons[3].localCoverImage = 'm4a1_hidden_cover.jpg';
    const nowIso = '2026-11-25T00:00:00Z';
    snapshot.filterExclusions = [
      {
        addonId: snapshot.addons[2].id,
        displayLevel: 'lazy_load',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[2].contentHash,
        currentFingerprint: snapshot.addons[2].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        addonId: snapshot.addons[3].id,
        displayLevel: 'hide_image',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[3].contentHash,
        currentFingerprint: snapshot.addons[3].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ];

    const requestedCacheKeys: string[] = [];
    invokeMock.mockImplementation(
      async (
        cmd: string,
        args?: { cacheKey?: string; targets?: FilterEvaluationTarget[] },
      ) => {
        if (cmd === 'read_cached_image') {
          if (args?.cacheKey) requestedCacheKeys.push(args.cacheKey);
          return [0xff, 0xd8, 0xff];
        }
        if (cmd === 'evaluate_filter_items') {
          return {
            policySignature: snapshot.filterPolicySignature ?? '',
            items: (args?.targets ?? []).map((t) => ({
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: false,
                decisionSource: 'model_safe' as const,
                evaluatedScore: 0.01,
                probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: [],
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: nowIso,
              },
            })),
          };
        }
        return snapshot;
      },
    );

    render(<App />);
    const yamaBtn = await screen.findByRole('button', { name: 'Yama Campaign Remastered' });
    const m4Btn = screen.getByRole('button', { name: 'Tactical M4A1 SOPMOD' });

    const yamaCard = yamaBtn.closest('article')!;
    const m4Card = m4Btn.closest('article')!;

    // Neither hide_image nor unclicked lazy_load renders <img> or invokes read_cached_image!
    expect(yamaCard.querySelector('img')).toBeNull();
    expect(m4Card.querySelector('img')).toBeNull();
    expect(requestedCacheKeys).toEqual([]);

    // Clicking Load preview on lazy_load loads ONLY that cover without opening the detail sheet!
    const loadPreviewBtn = within(yamaCard).getByRole('button', { name: 'Load preview' });
    fireEvent.click(loadPreviewBtn);

    await waitFor(() => {
      expect(requestedCacheKeys).toEqual(['yama_lazy_cover.jpg']);
      expect(yamaCard.querySelector('img')).not.toBeNull();
    });
    expect(m4Card.querySelector('img')).toBeNull();
    expect(screen.queryByRole('dialog', { name: 'Yama Campaign Remastered' })).toBeNull();
  });

  it('supports blur_card click-once text reveal while keeping image hidden, and subdivides Workshop detail gallery screenshots', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToWorkshop: true,
      flaggedAction: 'blur_card',
      subdivideModalities: true,
      maxImages: 4,
    };
    const policySig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySig;

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'search_workshop') {
        return previewEngine.searchWorkshop((args?.query as Parameters<typeof previewEngine.searchWorkshop>[0]) ?? {});
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature: policySig,
          cacheGeneration: 0,
          items: targets.map((t) => {
            if (t.targetKey === 'ws:3410887766') {
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: true,
                  decisionSource: 'model_direct_flag' as const,
                  evaluatedScore: 0.88,
                  probabilities: {
                    prob: 0.88,
                    goreProb: 0.88,
                    nsfwProb: 0.01,
                    textProb: 0.87,
                    titleProb: 0.87,
                    descriptionProb: 0.87,
                    imageProb: 0.88,
                    perImageProbs: [0.02, 0.88, 0.02],
                  },
                  textSensitive: true,
                  titleSensitive: true,
                  descriptionSensitive: true,
                  imageSensitive: true,
                  evaluatedImageIndices: [0, 1, 2],
                  sensitiveImageIndices: [1],
                  complete: true,
                  evaluatedAt: '2026-11-26T00:00:00Z',
                },
              };
            }
            return {
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: false,
                decisionSource: 'model_safe' as const,
                evaluatedScore: 0.01,
                probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: t.imageSources.map((_, idx) => idx),
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: '2026-11-26T00:00:00Z',
              },
            };
          }),
        };
      }
      return structuredClone(snapshot);
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const crimsonTitle = await screen.findByText('Crimson Gore Dissolve FX');
    const card = crimsonTitle.closest('article')!;

    // Zero-flash: card is already blurred with hidden cover and inert inner wrapper even while pending, then settles into reveal button
    expect(card.getAttribute('data-blur-card')).toBe('true');
    expect(card.querySelector('img')).toBeNull();
    expect(card.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);

    // First click on settled blurred card overlay: unblurs text & shows description, while STILL keeping image hidden!
    const revealBtn = await within(card).findByRole('button', {
      name: /Sensitive · Click to show text/,
    });
    fireEvent.click(revealBtn);

    expect(card.getAttribute('data-blur-card')).toBe('false');
    expect(
      within(card).getByText(
        'Extreme visceral dismemberment and gore shaders for infected closeups.',
      ),
    ).toBeTruthy();
    expect(card.querySelector('img')).toBeNull();

    // Second click (Inspect) opens Workshop SideSheet: text is readable, safe cover (0) & shot (2) unblurred, gore shot (1) blurred!
    fireEvent.click(within(card).getByRole('button', { name: 'Inspect' }));
    const sheet = await screen.findByRole('dialog', { name: 'Crimson Gore Dissolve FX' });

    expect(
      within(sheet).getByText(
        'Extreme visceral dismemberment and gore shaders for infected closeups.',
      ),
    ).toBeTruthy();

    // Cover image (index 0: #safe_cover) is NOT wrapped in blur container
    const coverImg = within(sheet).getByAltText('Crimson Gore Dissolve FX');
    expect(coverImg.closest('[data-filter-mode="blur"]')).toBeNull();

    // Gallery screenshot #2 (index 1: #gore_viscera_closeup) IS blurred, with working Show image / Blur image peek button
    const goreShotImg = within(sheet).getByAltText('Crimson Gore Dissolve FX #2');
    const goreBlurWrap = goreShotImg.closest('[data-filter-mode="blur"]')!;
    expect(goreBlurWrap).not.toBeNull();
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('true');

    fireEvent.click(within(sheet).getByRole('button', { name: 'Show image' }));
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('false');
    fireEvent.click(within(sheet).getByRole('button', { name: 'Blur image' }));
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('true');

    // Gallery screenshot #3 (index 2: #safe_comparison) remains unblurred
    const safeShotImg = within(sheet).getByAltText('Crimson Gore Dissolve FX #3');
    expect(safeShotImg.closest('[data-filter-mode="blur"]')).toBeNull();
  });

  it('manages fingerprint-bound exclusions across updates, hide_text masking, and sandbox testing', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = false;
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToLibrary: true,
    };
    const policySig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySig;

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'upsert_filter_exclusion') {
        const req = args?.request as UpsertFilterExclusionRequest;
        const addon = snapshot.addons.find((a) => a.id === req.addonId)!;
        const existingIdx = snapshot.filterExclusions.findIndex((e) => e.addonId === req.addonId);
        const existing = snapshot.filterExclusions[existingIdx];
        const bindFingerprint = req.bindFingerprint ?? existing?.bindFingerprint ?? false;
        const boundFingerprint =
          req.bindFingerprint === undefined
            ? existing?.boundFingerprint
            : req.bindFingerprint
              ? addon.contentHash
              : undefined;
        const now = '2026-11-26T00:00:00Z';
        const next = {
          addonId: req.addonId,
          displayLevel: req.displayLevel,
          bindFingerprint,
          boundFingerprint,
          currentFingerprint: addon.contentHash,
          fingerprintValid: !bindFingerprint || boundFingerprint === addon.contentHash,
          createdAt: existing?.createdAt ?? now,
          updatedAt: now,
        };
        if (existingIdx >= 0) snapshot.filterExclusions[existingIdx] = next;
        else snapshot.filterExclusions.unshift(next);
        return structuredClone(snapshot);
      }
      if (cmd === 'resolve_reconcile_issue') {
        const issueId = String(args?.issueId);
        snapshot.openIssues = snapshot.openIssues.filter((i) => i.id !== issueId);
        snapshot.addons[0].contentHash = 'adopted_workshop_hash_9999';
        for (const excl of snapshot.filterExclusions) {
          if (excl.addonId === snapshot.addons[0].id) {
            excl.currentFingerprint = snapshot.addons[0].contentHash;
            excl.fingerprintValid =
              !excl.bindFingerprint || excl.boundFingerprint === excl.currentFingerprint;
          }
        }
        return structuredClone(snapshot);
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature: policySig,
          cacheGeneration: 0,
          items: targets.map((t) => {
            const isSandbox = t.targetKey.startsWith('sandbox:');
            return {
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: isSandbox,
                decisionSource: isSandbox ? ('model_direct_flag' as const) : ('model_safe' as const),
                evaluatedScore: isSandbox ? 0.89 : 0.01,
                probabilities: isSandbox
                  ? { prob: 0.89, goreProb: 0.01, nsfwProb: 0.89 }
                  : { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: isSandbox,
                titleSensitive: isSandbox,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: t.imageSources.map((_, idx) => idx),
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: '2026-11-26T00:00:00Z',
              },
            };
          }),
        };
      }
      return structuredClone(snapshot);
    });

    const { container } = render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const detailSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });

    // Select Hide Images & Text and add fingerprint-bound exclusion
    const levelSelect = within(detailSheet).getByRole('combobox', {
      name: 'Display Level When Excluded',
    });
    fireEvent.click(levelSelect);
    fireEvent.click(
      within(screen.getByRole('listbox', { name: 'Display Level When Excluded' })).getByRole(
        'option',
        { name: 'Hide Images & Text' },
      ),
    );
    fireEvent.click(within(detailSheet).getByRole('button', { name: 'Add Exclusion' }));

    // Title & raw metadata are now masked by Hide Images & Text on both card and detail sheet!
    expect(
      (await screen.findAllByText('Sensitive title hidden · #2814104912')).length,
    ).toBeGreaterThanOrEqual(2);
    expect(
      within(detailSheet).getByText('Raw metadata masked by Hide Text exclusion level'),
    ).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Adopting Workshop update in Reconcile changes contentHash -> invalidates bound exclusion!
    fireEvent.click(screen.getByRole('button', { name: /Reconcile/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Overwrite with Workshop' }));
    const reconcileConfirm = await screen.findByRole('dialog', { name: 'Confirm File Action' });
    fireEvent.click(
      within(reconcileConfirm).getByRole('button', { name: 'Overwrite with Workshop' }),
    );
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Confirm File Action' })).toBeNull();
    });

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    expect(await screen.findByText('Exclusion hash expired')).toBeTruthy();
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });

    // Open detail sheet and click Rebind Current Fingerprint -> restores valid exclusion!
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const invalidatedSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(
      within(invalidatedSheet).getByText(
        'Addon fingerprint changed — this exclusion is invalidated',
      ),
    ).toBeTruthy();
    fireEvent.click(
      within(invalidatedSheet).getByRole('button', { name: 'Rebind Current Fingerprint' }),
    );
    expect(
      (await screen.findAllByText('Sensitive title hidden · #2814104912')).length,
    ).toBeGreaterThanOrEqual(2);
    fireEvent.keyDown(window, { key: 'Escape' });

    // Navigate to Settings -> Content Filter: check M3 Select/no-[title] compliance and run sandbox
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    await screen.findByText('Local Command Runner (Left4Filters stdio)');
    expect(container.querySelectorAll('select').length).toBe(0);
    expect(container.querySelectorAll('[title]').length).toBe(0);

    // Run Quick Test Sandbox
    fireEvent.change(screen.getByLabelText('Sample Title'), {
      target: { value: 'Explicit R18 Bikini Mod' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Run Test' }));

    expect(await screen.findByText('Verdict: Flagged')).toBeTruthy();
  });

  it('enforces Library exclusions with filter disabled, filters collapsed bundle.coverImage, and preserves decimal/negative typing in FilterSettingsSection', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = false;
    snapshot.config.filter.applyToLibrary = false;
    snapshot.config.collapseCampaignBundles = true;
    // Populate explicit bundle.coverImage owned by member addons[0] (which has hide_image exclusion)
    const explicitCoverSvg =
      'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23991111"/></svg>';
    snapshot.addons[0].coverImage = explicitCoverSvg;
    snapshot.bundles[0].coverImage = explicitCoverSvg;
    const nowIso = '2026-11-25T00:00:00Z';
    snapshot.filterExclusions = [
      {
        addonId: 'ws:2814104912',
        displayLevel: 'hide_image',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[0].contentHash,
        currentFingerprint: snapshot.addons[0].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        addonId: 'ws:3120481120',
        displayLevel: 'hide_text',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[3].contentHash,
        currentFingerprint: snapshot.addons[3].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ];

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'evaluate_filter_items') {
        return { policySignature: snapshot.filterPolicySignature ?? '', items: [] };
      }
      if (cmd === 'get_local_filter_status') {
        return {
          configured: false,
          serviceState: 'stopped',
          runningPid: null,
          modelName: null,
          modelVersion: null,
          visionProvider: null,
          stageMessage: null,
          lastError: null,
          cacheGeneration: 0,
        };
      }
      return snapshot;
    });

    render(<App />);

    // 1. Collapsed bundle with explicit bundle.coverImage still respects member hide_image exclusion (even with filter.enabled === false)!
    const bundleHeading = await screen.findByText('Chernobyl: Chapter One');
    const bundleCard = bundleHeading.closest('article')!;
    expect(bundleCard.querySelector('img')).toBeNull();

    // 2. hide_text exclusion masks Tactical M4A1 SOPMOD even when filter.enabled === false, and prevents raw title search leaks!
    expect(screen.queryByText('Tactical M4A1 SOPMOD')).toBeNull();
    expect(screen.getByText('Sensitive title hidden · #3120481120')).toBeTruthy();

    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: 'SOPMOD' } });
    expect(screen.queryByText('Sensitive title hidden · #3120481120')).toBeNull();

    fireEvent.change(searchInput, { target: { value: '3120481120' } });
    expect(screen.getByText('Sensitive title hidden · #3120481120')).toBeTruthy();

    // 3. FilterSettingsSection NumericTextField preserves intermediate '', '0.', '0.5' while focused and clamps on blur!
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const flagThresholdInput = (await screen.findByLabelText(
      'Direct Flag Threshold (0–1)',
    )) as HTMLInputElement;
    fireEvent.focus(flagThresholdInput);
    fireEvent.change(flagThresholdInput, { target: { value: '' } });
    expect(flagThresholdInput.value).toBe('');
    fireEvent.change(flagThresholdInput, { target: { value: '0.' } });
    expect(flagThresholdInput.value).toBe('0.');
    fireEvent.change(flagThresholdInput, { target: { value: '0.5' } });
    expect(flagThresholdInput.value).toBe('0.5');
    fireEvent.change(flagThresholdInput, { target: { value: '9.5' } });
    expect(flagThresholdInput.value).toBe('9.5');
    fireEvent.blur(flagThresholdInput);
    expect(flagThresholdInput.value).toBe('1');

    const maxImagesInput = screen.getByLabelText('Max Images per Item (1–8)') as HTMLInputElement;
    fireEvent.focus(maxImagesInput);
    fireEvent.change(maxImagesInput, { target: { value: '99' } });
    fireEvent.blur(maxImagesInput);
    expect(maxImagesInput.value).toBe('8');

    // 4. Clearing the launch command disables Test Command (Ping) and Start Local Worker until filled.
    const cmdInput = screen.getByLabelText('Launch Command (stdio)') as HTMLInputElement;
    const localSection = within(cmdInput.closest('section')!);
    fireEvent.change(cmdInput, { target: { value: '   ' } });
    const pingBtn = localSection.getByRole('button', {
      name: 'Test Command (Ping)',
    }) as HTMLButtonElement;
    const startBtn = localSection.getByRole('button', {
      name: 'Start Local Worker',
    }) as HTMLButtonElement;
    expect(pingBtn.disabled).toBe(true);
    expect(startBtn.disabled).toBe(true);

    fireEvent.change(cmdInput, { target: { value: 'python l4filter.py --stdio' } });
    await waitFor(() => {
      expect(pingBtn.disabled).toBe(false);
      expect(startBtn.disabled).toBe(false);
    });
  });

  it('shows evaluation progress, logs failed and incomplete checks, and rechecks them from settings', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = false;
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToLibrary = true;
    snapshot.config.filter.flaggedAction = 'blur_card';
    const canonicalSig = computeFilterPolicySignature(snapshot.config.filter);
    expect(canonicalSig).toMatch(/^pol_[0-9a-f]{32}$/);
    snapshot.filterPolicySignature = canonicalSig;

    // Add extra addons so total uncached items > 4 (verifies bounded per-card concurrent evaluation)
    const templateAddon = snapshot.addons[3];
    for (let idx = 0; idx < 5; idx += 1) {
      const wid = `990000${idx}`;
      snapshot.addons.push({
        ...structuredClone(templateAddon),
        id: `ws:${wid}`,
        workshopId: wid,
        title: `Extra Safe Addon ${idx}`,
        addonTitle: `Extra Safe Addon ${idx}`,
        workshopTitle: `Extra Safe Addon ${idx}`,
        contentHash: `hash_extra_${idx}`,
      });
    }

    const nowIso = '2026-11-26T00:00:00Z';
    const validAddon1Rev = buildAddonRevisionHint(snapshot.addons[1]);
    snapshot.cachedFilterVerdicts = [
      {
        // Stale revisionHint for addons[0] (ws:2814104912) -> MUST be ignored and re-evaluated!
        targetKey: 'addon:ws:2814104912',
        revisionHint: 'stale_outdated_revision_000',
        flagged: false,
        decisionSource: 'model_safe',
        evaluatedScore: 0.01,
        probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
        textSensitive: false,
        titleSensitive: false,
        descriptionSensitive: false,
        imageSensitive: false,
        evaluatedImageIndices: [],
        sensitiveImageIndices: [],
        complete: true,
        evaluatedAt: nowIso,
      },
      {
        // Matching current revisionHint for addons[1] (ws:2814105100) -> hydrated without re-evaluation!
        targetKey: 'addon:ws:2814105100',
        revisionHint: validAddon1Rev,
        flagged: false,
        decisionSource: 'model_safe',
        evaluatedScore: 0.01,
        probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
        textSensitive: false,
        titleSensitive: false,
        descriptionSensitive: false,
        imageSensitive: false,
        evaluatedImageIndices: [],
        sensitiveImageIndices: [],
        complete: true,
        evaluatedAt: nowIso,
      },
    ];

    let inFlightEvalCount = 0;
    let maxObservedConcurrency = 0;
    let evalRound = 0;
    const evaluatedTargetBatches: string[][] = [];
    let releaseSlowCard: (() => void) | null = null;
    const expectedFirstPassCount = snapshot.addons.length - 1;

    invokeMock.mockImplementation(
      async (cmd: string, args?: { targets?: FilterEvaluationTarget[]; config?: AppConfig }) => {
        if (cmd === 'save_config' && args?.config) {
          snapshot.config = structuredClone(args.config);
          return snapshot.config;
        }
        if (cmd === 'get_local_filter_status') {
          return {
            env: { gitAvailable: true, pythonAvailable: true, venvAvailable: true },
            deployed: false,
            serviceState: 'stopped',
            updateAvailable: false,
            recentCommits: [],
          };
        }
        if (cmd === 'evaluate_filter_items') {
          const targets = args?.targets ?? [];
          evaluatedTargetBatches.push(targets.map((t) => t.targetKey));
          inFlightEvalCount += 1;
          maxObservedConcurrency = Math.max(maxObservedConcurrency, inFlightEvalCount);

          if (evalRound === 0 && targets.some((t) => t.targetKey === 'addon:ws:2814104912')) {
            await new Promise<void>((resolve) => {
              releaseSlowCard = resolve;
            });
          }

          inFlightEvalCount -= 1;
          return {
            policySignature: canonicalSig,
            items: targets.map((t) => {
              if (evalRound === 0 && t.targetKey === 'addon:ws:2814104912') {
                return {
                  targetKey: t.targetKey,
                  status: 'completed' as const,
                  complete: false,
                  verdict: {
                    targetKey: t.targetKey,
                    revisionHint: t.revisionHint,
                    flagged: true,
                    decisionSource: 'model_direct_flag' as const,
                    evaluatedScore: 0.93,
                    probabilities: { prob: 0.93, goreProb: 0.01, nsfwProb: 0.92 },
                    textSensitive: false,
                    titleSensitive: false,
                    descriptionSensitive: false,
                    imageSensitive: false,
                    evaluatedImageIndices: [],
                    sensitiveImageIndices: [],
                    complete: false,
                    evaluatedAt: nowIso,
                  },
                };
              }
              if (evalRound === 0 && t.targetKey === 'addon:ws:3011942811') {
                return {
                  targetKey: t.targetKey,
                  status: 'failed' as const,
                  error: 'Preview image fetch failed',
                };
              }
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: false,
                  decisionSource: 'model_safe' as const,
                  evaluatedScore: 0.01,
                  probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                  textSensitive: false,
                  titleSensitive: false,
                  descriptionSensitive: false,
                  imageSensitive: false,
                  evaluatedImageIndices: [],
                  sensitiveImageIndices: [],
                  complete: true,
                  evaluatedAt: nowIso,
                },
              };
            }),
          };
        }
        return snapshot;
      },
    );

    render(<App />);

    // Fast cards finish and update immediately while the slow card (Chernobyl: Chapter One) stays pending!
    await waitFor(() => {
      expect(releaseSlowCard).not.toBeNull();
      expect(evaluatedTargetBatches.length).toBe(expectedFirstPassCount);
    });
    expect(evaluatedTargetBatches.every((batch) => batch.length === 1)).toBe(true);
    expect(maxObservedConcurrency).toBeLessThanOrEqual(4);
    const pendingCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
    expect(
      within(pendingCard).getByRole('progressbar', { name: 'Evaluating content safety…' }),
    ).toBeTruthy();
    expect(within(pendingCard).queryByText('Evaluating content safety…')).toBeNull();
    // Already-finished safe cards are unblurred before the slow card finishes!
    const fastSettledCard = screen.getByText('Tactical M4A1 SOPMOD').closest('article')!;
    expect(fastSettledCard.getAttribute('data-blur-card')).toBe('false');

    // Release slow card -> settles into failure state
    await act(async () => {
      releaseSlowCard?.();
    });
    await waitFor(() => {
      const chernobylCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
      expect(
        within(chernobylCard).getByRole('button', { name: 'Content check failed · Show text' }),
      ).toBeTruthy();
    });

    const allFirstPassTargets = evaluatedTargetBatches.flat();
    // Stale cached addon:ws:2814104912 WAS re-evaluated; valid cached addon:ws:2814105100 was NOT!
    expect(allFirstPassTargets).toContain('addon:ws:2814104912');
    expect(allFirstPassTargets).not.toContain('addon:ws:2814105100');

    const chernobylCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
    const yamaCard = screen.getByText('Yama Campaign Remastered').closest('article')!;
    for (const card of [chernobylCard, yamaCard]) {
      expect(
        within(card).getByRole('button', { name: 'Content check failed · Show text' }),
      ).toBeTruthy();
      expect(within(card).queryByRole('button', { name: /Sensitive/ })).toBeNull();
      expect(card.querySelector('img')).toBeNull();
    }
    expect(screen.queryByRole('button', { name: /Retry|Recheck failed items/ })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));
    const displaySelect = screen.getByRole('combobox', { name: 'Display After a Failed Check' });
    expect(displaySelect.textContent).toBe('Show Failure Notice');
    fireEvent.click(displaySelect);
    fireEvent.click(screen.getByRole('option', { name: 'Use Sensitive Content Display' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(snapshot.config.filter.failureDisplay).toBe('as_flagged'));

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    const sensitiveDisplayCard = screen.getByText('Yama Campaign Remastered').closest('article')!;
    expect(
      within(sensitiveDisplayCard).getByRole('button', { name: 'Sensitive · Click to show text' }),
    ).toBeTruthy();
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
    expect(
      evaluatedTargetBatches.slice(expectedFirstPassCount).flat().sort(),
    ).toEqual([
      'addon:ws:2814104912',
      'addon:ws:3011942811',
    ]);
    expect(screen.getByText('Preview image fetch failed')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    await waitFor(() => {
      for (const title of ['Chernobyl: Chapter One', 'Yama Campaign Remastered']) {
        expect(screen.getByText(title).closest('article')?.getAttribute('data-blur-card')).toBe('false');
      }
    });

    // Native CoreEvent filter_verdicts_updated with canonical pol_... policySignature is accepted!
    await act(async () => {
      emitCoreEvent({
          type: 'filter_verdicts_updated',
          policySignature: canonicalSig,
          verdicts: [
            {
              targetKey: 'addon:ws:3120481120',
              revisionHint: buildAddonRevisionHint(snapshot.addons[3]),
              flagged: true,
              decisionSource: 'model_direct_flag',
              evaluatedScore: 0.93,
              probabilities: { prob: 0.93, goreProb: 0.92, nsfwProb: 0.01 },
              textSensitive: true,
              titleSensitive: true,
              descriptionSensitive: false,
              imageSensitive: true,
              evaluatedImageIndices: [],
              sensitiveImageIndices: [],
              complete: true,
              evaluatedAt: '2026-11-26T00:01:00Z',
            },
          ],
        });
    });

    const m4Card = screen.getByText('Tactical M4A1 SOPMOD').closest('article')!;
    expect(m4Card.getAttribute('data-blur-card')).toBe('true');
  });

  it('preserves newly saved enabled state and thresholds when deploying local filter from dirty settings', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = false;
    snapshot.config.filter.flagThreshold = 0.72;
    const savedConfigs: AppConfig[] = [];

    invokeMock.mockImplementation(
      async (cmd: string, args?: { config?: AppConfig; targets?: FilterEvaluationTarget[] }) => {
        if (cmd === 'save_config' && args?.config) {
          const cloned = structuredClone(args.config);
          savedConfigs.push(cloned);
          snapshot.config = cloned;
          return cloned;
        }
        if (cmd === 'start_local_filter_service') {
          return {
            configured: true,
            serviceState: 'running',
            runningPid: 12345,
            modelName: 'Left4FiltersModel',
            modelVersion: '1.1.0',
            visionProvider: 'CPUExecutionProvider',
            stageMessage: 'Local filter worker running',
            lastError: null,
            cacheGeneration: 0,
          };
        }
        if (cmd === 'get_local_filter_status') {
          return {
            configured: true,
            serviceState: 'stopped',
            runningPid: null,
            modelName: null,
            modelVersion: null,
            visionProvider: null,
            stageMessage: null,
            lastError: null,
            cacheGeneration: 0,
          };
        }
        if (cmd === 'evaluate_filter_items') {
          return {
            policySignature: computeFilterPolicySignature(snapshot.config.filter),
            items: (args?.targets ?? []).map((t) => ({
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: false,
                decisionSource: 'model_safe' as const,
                evaluatedScore: 0.01,
                probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: [],
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: '2026-11-26T00:00:00Z',
              },
            })),
          };
        }
        return snapshot;
      },
    );

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const enableSwitch = await screen.findByRole('switch', {
      name: 'Enable Sensitive Content Filter',
    });
    expect(enableSwitch.getAttribute('aria-checked')).toBe('false');

    // Dirty edits: enable filter + set Direct Flag Threshold to 0.55, then immediately click Start Local Worker!
    fireEvent.click(enableSwitch);
    const flagInput = screen.getByLabelText('Direct Flag Threshold (0–1)') as HTMLInputElement;
    fireEvent.focus(flagInput);
    fireEvent.change(flagInput, { target: { value: '0.55' } });
    fireEvent.blur(flagInput);

    const startBtn = await screen.findByRole('button', { name: 'Start Local Worker' });
    fireEvent.click(startBtn);

    await screen.findByText('Local filter worker running');
    expect(savedConfigs.length).toBeGreaterThanOrEqual(1);
    expect(savedConfigs[0].filter.enabled).toBe(true);
    expect(savedConfigs[0].filter.flagThreshold).toBe(0.55);

    // After worker starts, newly saved enabled=true and flagThreshold=0.55 MUST remain intact!
    expect(
      screen
        .getByRole('switch', { name: 'Enable Sensitive Content Filter' })
        .getAttribute('aria-checked'),
    ).toBe('true');
    expect((screen.getByLabelText('Direct Flag Threshold (0–1)') as HTMLInputElement).value).toBe(
      '0.55',
    );
  });

  it('omits hidden-member bundle.coverImage on UI cards and includes hiddenCard addon changes in PresetDetailPane and BundleInspectorSheet with redacted names', async () => {
    const initial = await previewEngine.getDashboardSnapshot();
    // Make addons[1] (ws:2814105100, in Chernobyl bundle) an explicit NSFW item that will become hiddenCard under hide_card!
    const hiddenMemberCover =
      'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23ff00aa"/></svg>';
    initial.addons[0].coverImage = undefined;
    initial.addons[0].localCoverImage = undefined;
    initial.addons[1].title = 'Explicit R18 Bikini Assets Pack';
    initial.addons[1].addonTitle = 'Explicit R18 Bikini Assets Pack';
    initial.addons[1].workshopTitle = 'Explicit R18 Bikini Assets Pack';
    initial.addons[1].enabled = false;
    initial.addons[1].coverImage = hiddenMemberCover;
    // Bundle cover points to the hidden member's image!
    initial.bundles[0].coverImage = hiddenMemberCover;

    // Profile enables ONLY already-enabled addons PLUS the disabled hidden addon (ws:2814105100), so ONLY the hidden addon is in toEnable!
    const currentlyEnabledLoadingIds = initial.addons
      .filter((a) => a.installState === 'installed' && a.primaryDir === 'loading' && a.enabled)
      .map((a) => a.id);
    await previewEngine.saveProfile({
      id: 'prof-hidden-diff',
      name: 'Hidden Diff Loadout',
      description: 'Toggles a hidden addon on disk',
      enabledAddonIds: ['ws:2814105100', ...currentlyEnabledLoadingIds],
    });

    // Mutate previewEngine state via saveConfig + updating addons/bundles through previewEngine reset/snapshot
    // Wait: previewEngine.getDashboardSnapshot() clones state, so let's run in Tauri mock mode with full snapshot control!
    setTauriMode(true);
    initial.profiles = [
      {
        id: 'prof-hidden-diff',
        name: 'Hidden Diff Loadout',
        description: 'Toggles a hidden addon on disk',
        enabledAddonIds: ['ws:2814105100', ...currentlyEnabledLoadingIds],
      },
    ];
    initial.config.collapseCampaignBundles = true;
    initial.config.filter.enabled = true;
    initial.config.filter.applyToLibrary = true;
    initial.config.filter.flaggedAction = 'hide_card';
    const sig = computeFilterPolicySignature(initial.config.filter);
    initial.filterPolicySignature = sig;

    invokeMock.mockImplementation(
      async (cmd: string, args?: { targets?: FilterEvaluationTarget[] }) => {
        if (cmd === 'evaluate_filter_items') {
          return {
            policySignature: sig,
            items: (args?.targets ?? []).map((t) => {
              const isFlagged = t.targetKey === 'addon:ws:2814105100';
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: isFlagged,
                  decisionSource: isFlagged
                    ? ('model_direct_flag' as const)
                    : ('model_safe' as const),
                  evaluatedScore: isFlagged ? 0.94 : 0.01,
                  probabilities: {
                    prob: isFlagged ? 0.94 : 0.01,
                    goreProb: 0.01,
                    nsfwProb: isFlagged ? 0.94 : 0.005,
                  },
                  textSensitive: isFlagged,
                  titleSensitive: isFlagged,
                  descriptionSensitive: false,
                  imageSensitive: isFlagged,
                  evaluatedImageIndices: isFlagged ? [0] : [],
                  sensitiveImageIndices: isFlagged ? [0] : [],
                  complete: true,
                  evaluatedAt: '2026-11-26T00:00:00Z',
                },
              };
            }),
          };
        }
        return initial;
      },
    );

    const { container } = render(<App />);
    const bundleTitle = await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });

    // 1. Collapsed bundle in Library MUST NOT display the hidden member's cover image!
    const libBundleCard = bundleTitle.closest('article')!;
    expect(libBundleCard.querySelector('img')).toBeNull();

    // 2. Organize -> Bundles view also omits the hidden member's cover image!
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    fireEvent.click(treeNav.getByRole('button', { name: /Bundles/ }));
    const orgBundleMatches = await screen.findAllByText('Chernobyl: Chapter One');
    const orgBundleCard = orgBundleMatches[0].closest('article')!;
    expect(orgBundleCard.querySelector('img')).toBeNull();

    // 3. Organize -> Profiles sidebar item opens inline PresetDetailPane showing Enable +1 (NOT 'No changes'!) and redacted names!
    fireEvent.click(treeNav.getByRole('button', { name: /Hidden Diff Loadout/ }));
    const contentEl = document.querySelector('.l4a-organize-content') as HTMLElement;
    const content = within(contentEl);
    expect(await content.findByText('Hidden Diff Loadout')).toBeTruthy();
    expect(content.queryByText('Already matches current state')).toBeNull();
    expect(content.getAllByText('Enable +1').length).toBeGreaterThanOrEqual(1);
    expect(
      content.getAllByText('Sensitive title hidden · #2814105100').length,
    ).toBeGreaterThanOrEqual(1);
    expect(content.queryByText('Explicit R18 Bikini Assets Pack')).toBeNull();
  });

  it('preserves invalidated exclusion bindings on display-level change, and redacts download/update task titles and toasts', async () => {
    setTauriMode(true);
    const initial = await previewEngine.getDashboardSnapshot();
    const targetAddon = {
      ...initial.addons[0],
      id: 'ws:2814199999',
      workshopId: '2814199999',
      title: 'Top Secret Sensitive Addon',
      workshopTitle: 'Top Secret Sensitive Addon',
      addonTitle: 'Top Secret Sensitive Addon',
      installState: 'installed' as const,
      updateAvailable: true,
      contentHash: 'hash-v2-changed',
    };
    initial.addons = [targetAddon];
    initial.bundles = [];
    initial.filterExclusions = [
      {
        addonId: targetAddon.id,
        displayLevel: 'hide_text',
        bindFingerprint: true,
        boundFingerprint: 'hash-v1-original',
        fingerprintValid: false,
        createdAt: '2026-11-26T00:00:00Z',
        updatedAt: '2026-11-26T00:00:00Z',
      },
    ];
    initial.config = {
      ...initial.config,
      filter: {
        ...initial.config.filter,
        enabled: true,
        applyToLibrary: true,
        flaggedAction: 'blur_card',
      },
    };
    // Mark addon flagged with titleSensitive so even with invalidated exclusion it stays title-redacted
    initial.cachedFilterVerdicts = [
      {
        targetKey: `addon:${targetAddon.id}`,
        revisionHint: undefined,
        flagged: true,
        decisionSource: 'model_direct_flag',
        evaluatedScore: 0.95,
        probabilities: { prob: 0.95, goreProb: 0.01, nsfwProb: 0.95 },
        textSensitive: true,
        titleSensitive: true,
        descriptionSensitive: false,
        imageSensitive: true,
        evaluatedImageIndices: [0],
        sensitiveImageIndices: [0],
        complete: true,
        evaluatedAt: '2026-11-26T00:00:00Z',
      },
    ];

    const upsertCalls: Array<Record<string, unknown>> = [];
    const updateCalls: Array<Record<string, unknown>> = [];

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot' || cmd === 'scan_workspace') {
        return initial;
      }
      if (cmd === 'get_local_filter_status') {
        return {
          deployed: false,
          serviceState: 'not_deployed',
          env: { gitAvailable: true, pythonAvailable: true, venvAvailable: true },
          updateAvailable: false,
          recentCommits: [],
        };
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as Array<{ targetKey: string; revisionHint?: string }>) ?? [];
        return {
          policySignature: initial.filterPolicySignature ?? 'pol_test',
          cacheGeneration: 0,
          items: targets.map((t) => ({
            targetKey: t.targetKey,
            status: 'completed',
            complete: true,
            verdict: {
              ...initial.cachedFilterVerdicts![0],
              targetKey: t.targetKey,
              revisionHint: t.revisionHint,
            },
          })),
        };
      }
      if (cmd === 'upsert_filter_exclusion') {
        const req = (args?.request as Record<string, unknown>) ?? {};
        upsertCalls.push(req);
        return initial;
      }
      if (cmd === 'update_workshop_item') {
        updateCalls.push(args ?? {});
        return targetAddon;
      }
      return initial;
    });

    render(<App />);

    // 1. Go to Settings -> Content Filter
    fireEvent.click(await screen.findByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const levelSelect = await screen.findByRole('combobox', { name: 'Display Level When Excluded' });
    fireEvent.click(levelSelect);
    fireEvent.click(
      within(screen.getByRole('listbox', { name: 'Display Level When Excluded' })).getByRole(
        'option',
        { name: /Blur/ },
      ),
    );
    await waitFor(() => expect(upsertCalls.length).toBe(1));
    expect(upsertCalls[0]).toEqual({
      addonId: targetAddon.id,
      displayLevel: 'blur_image',
      note: undefined,
    });
    expect('bindFingerprint' in upsertCalls[0]).toBe(false);

    // 2. Open the excluded addon detail sheet and click Update:
    //    both update_workshop_item titleHint and the completion toast must NOT leak the raw title!
    fireEvent.click(screen.getByRole('button', { name: /#2814199999/ }));
    const sheet = await screen.findByRole('dialog');
    fireEvent.click(within(sheet).getByRole('button', { name: 'Update' }));

    await waitFor(() => expect(updateCalls.length).toBe(1));
    expect(updateCalls[0].titleHint).toBeUndefined();
    await waitFor(() => {
      expect(screen.getByText('Updated · Sensitive title hidden · #2814199999')).toBeTruthy();
    });
    expect(screen.queryByText(/Updated · Top Secret Sensitive Addon/)).toBeNull();
  });

  it('saves only filter config on Start Local Worker without flushing unsaved path edits and shields pending Direct Inspect text in WorkshopView', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToWorkshop = true;
    snapshot.config.filter.flaggedAction = 'blur_card';

    const saveCalls: Array<{ config: AppConfig; forceRescan?: boolean }> = [];
    let scanCalls = 0;

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') {
        return snapshot;
      }
      if (cmd === 'scan_workspace') {
        scanCalls += 1;
        return snapshot;
      }
      if (cmd === 'save_config') {
        const nextCfg = args?.config as AppConfig;
        saveCalls.push({ config: structuredClone(nextCfg) });
        snapshot.config = structuredClone(nextCfg);
        return snapshot.config;
      }
      if (cmd === 'start_local_filter_service') {
        return {
          configured: true,
          serviceState: 'running',
          runningPid: 4242,
          modelName: 'Left4FiltersModel',
          modelVersion: '1.1.0',
          visionProvider: 'CPUExecutionProvider',
          stageMessage: 'Running',
          lastError: null,
          cacheGeneration: 5,
        };
      }
      if (cmd === 'get_local_filter_status') {
        return {
          configured: true,
          serviceState: 'stopped',
          runningPid: null,
          modelName: null,
          modelVersion: null,
          visionProvider: null,
          stageMessage: null,
          lastError: null,
          cacheGeneration: 0,
        };
      }
      if (cmd === 'search_workshop') {
        const searchQuery = args?.query as { query?: string } | undefined;
        if (searchQuery?.query === '99887766') {
          return {
            items: [
              {
                workshopId: '99887766',
                fileType: 'item',
                status: 'active',
                title: 'Unverified Explicit Mod Title',
                description: 'Unverified Explicit Description Body',
                creatorName: 'SecretAuthorName',
                tags: ['Survivors'],
                dependencies: [],
                collectionChildren: [],
                source: 'catalog_server',
                fetchedAt: '2026-11-26T00:00:00Z',
              },
            ],
            total: 1,
            page: 1,
            pageSize: 24,
            source: 'catalog_server',
          };
        }
        return { items: [], total: 0, page: 1, pageSize: 24, source: 'catalog_server' };
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as Array<{ targetKey: string; revisionHint?: string }>) ?? [];
        if (targets.some((t) => t.targetKey === 'ws:99887766')) {
          // Keep evaluation pending so card renders while unverified!
          return new Promise(() => {});
        }
        return {
          policySignature: snapshot.filterPolicySignature ?? 'pol_test',
          cacheGeneration: 0,
          items: targets.map((t) => ({
            targetKey: t.targetKey,
            status: 'completed',
            complete: true,
            verdict: {
              targetKey: t.targetKey,
              revisionHint: t.revisionHint,
              flagged: false,
              decisionSource: 'model_safe',
              evaluatedScore: 0.01,
              probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
              textSensitive: false,
              titleSensitive: false,
              descriptionSensitive: false,
              imageSensitive: false,
              evaluatedImageIndices: [],
              sensitiveImageIndices: [],
              complete: true,
              evaluatedAt: '2026-11-26T00:00:00Z',
            },
          })),
        };
      }
      return snapshot;
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    // 1. Edit Loading Dir on Paths tab (unsaved), then edit a Filter setting and click Start Local Worker
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    const loadingInput = (await screen.findByLabelText(
      'Manual Addons Directory (addons)',
    )) as HTMLInputElement;
    const originalLoadingDir = loadingInput.value;
    fireEvent.change(loadingInput, { target: { value: '/tmp/unsaved-custom-loading-dir' } });

    fireEvent.click(screen.getByRole('button', { name: 'Content Filter' }));
    const flagInput = (await screen.findByLabelText('Direct Flag Threshold (0–1)')) as HTMLInputElement;
    fireEvent.focus(flagInput);
    fireEvent.change(flagInput, { target: { value: '0.61' } });
    fireEvent.blur(flagInput);

    const scanCallsBeforeStart = scanCalls;
    fireEvent.click(await screen.findByRole('button', { name: 'Start Local Worker' }));
    await waitFor(() => expect(saveCalls.length).toBe(1));
    expect(saveCalls[0].config.filter.flagThreshold).toBe(0.61);
    expect(saveCalls[0].config.loadingDir).toBe(originalLoadingDir);
    expect(scanCalls).toBe(scanCallsBeforeStart);

    // Switching back to Paths tab still preserves the unsaved loadingDir edit
    fireEvent.click(screen.getByRole('button', { name: 'Paths' }));
    expect(
      ((await screen.findByLabelText('Manual Addons Directory (addons)')) as HTMLInputElement)
        .value,
    ).toBe('/tmp/unsaved-custom-loading-dir');

    // 2. Navigate to Workshop and search Workshop ID 99887766 under blur_card while pending
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const wsSearchInput = await screen.findByPlaceholderText('Search Workshop, ID, or URL');
    fireEvent.change(wsSearchInput, { target: { value: '99887766' } });
    fireEvent.submit(wsSearchInput.closest('form')!);

    const pendingTitleEl = await screen.findByText('Unverified Explicit Mod Title');
    const card = pendingTitleEl.closest('article')!;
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
  ] as const)('reveals Workshop ID search result text after a partial check (%s)', async (
    failureDisplay,
    revealLabel,
  ) => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToLibrary: false,
      applyToWorkshop: true,
      flaggedAction: 'blur_card',
      failureDisplay,
    };
    const policySig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySig;
    const workshopId = '66778899';
    const title = 'Direct Inspect Preview';
    const description = 'Description for the directly inspected item';

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'search_workshop') {
        const query = (args?.query as { query?: string } | undefined)?.query;
        if (query === workshopId) {
          return {
            items: [
              {
                workshopId,
                fileType: 'item',
                status: 'active',
                title,
                description,
                previewUrl: 'https://example.test/gore-cover.jpg',
                previews: [{ previewType: 0, url: 'error://gallery-unavailable' }],
                tags: [],
                dependencies: [],
                collectionChildren: [],
                source: 'catalog_server',
                fetchedAt: '2026-11-26T00:00:00Z',
              },
            ],
            total: 1,
            page: 1,
            pageSize: 24,
            source: 'catalog_server',
          };
        }
        return { items: [], total: 0, page: 1, pageSize: 24, source: 'catalog_server' };
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature: policySig,
          cacheGeneration: 0,
          items: targets.map((t) => ({
            targetKey: t.targetKey,
            status: 'completed' as const,
            complete: false,
            verdict: {
              targetKey: t.targetKey,
              revisionHint: t.revisionHint,
              flagged: true,
              decisionSource: 'model_direct_flag' as const,
              evaluatedScore: 0.87,
              probabilities: { prob: 0.87, goreProb: 0.87, nsfwProb: 0.01 },
              textSensitive: false,
              titleSensitive: false,
              descriptionSensitive: false,
              imageSensitive: true,
              evaluatedImageIndices: [0],
              sensitiveImageIndices: [0],
              complete: false,
              evaluatedAt: '2026-11-26T00:00:00Z',
            },
          })),
        };
      }
      return structuredClone(snapshot);
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const wsSearchInput = await screen.findByPlaceholderText('Search Workshop, ID, or URL');
    fireEvent.change(wsSearchInput, { target: { value: workshopId } });
    fireEvent.submit(wsSearchInput.closest('form')!);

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
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = false;
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToLibrary = true;
    snapshot.config.filter.applyToWorkshop = true;
    snapshot.config.filter.flaggedAction = 'blur_card';
    snapshot.addons[3].author = 'HiddenPickerAuthor';
    const sig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = sig;

    invokeMock.mockImplementation(
      async (
        cmd: string,
        args?: { targets?: FilterEvaluationTarget[]; query?: { query?: string } },
      ) => {
        if (cmd === 'search_workshop') {
          if (args?.query?.query?.includes('66778899')) {
            return {
              items: [
                {
                  workshopId: '66778899',
                  fileType: 'item',
                  status: 'active',
                  title: 'Explicit Flagged Direct Mod',
                  description: 'Explicit Flagged Direct Description',
                  creatorName: 'ExplicitCreator',
                  tags: ['ExplicitTag'],
                  dependencies: [],
                  collectionChildren: [],
                  source: 'catalog_server',
                  fetchedAt: '2026-11-26T00:00:00Z',
                },
              ],
              total: 1,
              page: 1,
              pageSize: 24,
              source: 'catalog_server',
            };
          }
          return { items: [], total: 0, page: 1, pageSize: 24, source: 'catalog_server' };
        }
        if (cmd === 'evaluate_filter_items') {
          const targets = args?.targets ?? [];
          return {
            policySignature: sig,
            cacheGeneration: 0,
            items: targets.map((t) => {
              const isFlagged =
                t.targetKey === 'ws:66778899' || t.targetKey === `addon:${snapshot.addons[3].id}`;
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: isFlagged,
                  decisionSource: isFlagged
                    ? ('model_direct_flag' as const)
                    : ('model_safe' as const),
                  evaluatedScore: isFlagged ? 0.96 : 0.01,
                  probabilities: { prob: isFlagged ? 0.96 : 0.01, goreProb: 0.01, nsfwProb: isFlagged ? 0.96 : 0.01 },
                  textSensitive: isFlagged,
                  titleSensitive: isFlagged,
                  descriptionSensitive: isFlagged,
                  imageSensitive: isFlagged,
                  evaluatedImageIndices: [],
                  sensitiveImageIndices: [],
                  complete: true,
                  evaluatedAt: '2026-11-26T00:00:00Z',
                },
              };
            }),
          };
        }
        return snapshot;
      },
    );

    const { container } = render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });

    // 1. Organize -> Campaigns (right-click -> Add Addons) must redact author of unrevealed blur_card flagged addon
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    const campaignsBtn = treeNav.getByRole('button', { name: /Campaigns/ });
    fireEvent.contextMenu(campaignsBtn);
    const menu = await screen.findByRole('menu', { name: 'Campaigns' });
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Add Addons' }));
    const membersDialog = await screen.findByRole('dialog', {
      name: /Campaigns · Add Addons/,
    });
    expect(within(membersDialog).queryByText('HiddenPickerAuthor')).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape' });

    // 2. Workshop URL search of a flagged mod shields sensitive text until user clicks reveal button
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const wsSearchInput = await screen.findByPlaceholderText('Search Workshop, ID, or URL');
    fireEvent.change(wsSearchInput, {
      target: { value: 'https://steamcommunity.com/sharedfiles/filedetails/?id=66778899' },
    });
    fireEvent.submit(wsSearchInput.closest('form')!);

    const revealBtn = await screen.findByRole('button', {
      name: /Sensitive · Click to show text/,
    });
    const flaggedCard = revealBtn.closest('article')!;
    expect(flaggedCard.getAttribute('data-blur-card')).toBe('true');
    expect(flaggedCard.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);
    expect(screen.queryByRole('button', { name: 'Explicit Flagged Direct Mod' })).toBeNull();
    expect(screen.queryByText('Explicit Flagged Direct Description')).toBeNull();

    // Clicking the reveal button exposes the text cleanly and allows inspecting details
    fireEvent.click(revealBtn);
    expect(flaggedCard.getAttribute('data-blur-card')).toBe('false');
    expect(screen.getByRole('button', { name: 'Explicit Flagged Direct Mod' })).toBeTruthy();
    expect(screen.getByText('ExplicitCreator')).toBeTruthy();
    expect(screen.getByText('Explicit Flagged Direct Description')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Inspect' }));
    const sheet = await screen.findByRole('dialog');
    expect(within(sheet).getByText('Explicit Flagged Direct Mod')).toBeTruthy();
    expect(within(sheet).getByText('ExplicitCreator')).toBeTruthy();
    expect(within(sheet).getByText('Explicit Flagged Direct Description')).toBeTruthy();
  });

  it('prevents collapsed campaign bundle search from leaking a redacted member bundle.name while still matching map IDs', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = true;
    const nowIso = '2026-11-25T00:00:00Z';
    // Redact text on member addons[0] ("Chernobyl: Chapter One"), leaving sibling addons[1] ("Chernobyl Assets Pack") clean
    snapshot.filterExclusions = [
      {
        addonId: 'ws:2814104912',
        displayLevel: 'hide_text',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[0].contentHash,
        currentFingerprint: snapshot.addons[0].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ];
    invokeMock.mockResolvedValue(snapshot);

    render(<App />);
    // Collapsed bundle card uses redacted fallback label instead of raw bundle.name
    await screen.findByText('Sensitive title hidden · #2814104912');
    expect(screen.queryByText('Chernobyl: Chapter One')).toBeNull();

    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    // Searching the redacted part ("Chapter One") must NOT match via raw bundle.name
    fireEvent.change(searchInput, { target: { value: 'Chapter One' } });
    expect(screen.queryByText('Sensitive title hidden · #2814104912')).toBeNull();

    // Searching by map code ("l4d2_chernobyl_01") still finds the collapsed bundle card
    fireEvent.change(searchInput, { target: { value: 'l4d2_chernobyl_01' } });
    expect(screen.getByText('Sensitive title hidden · #2814104912')).toBeTruthy();
  });

  it('redacts contentTags on hidden cards and keeps revealed hidden card tags searchable and filterable', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const target = snapshot.addons.find((a) => a.title === 'Tactical M4A1 SOPMOD')!;
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToLibrary: true,
      flaggedAction: 'hide_card',
      subdivideModalities: true,
    };
    const policySignature = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySignature;
    const evaluatedAt = new Date().toISOString();

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature,
          cacheGeneration: 0,
          items: targets.map(({ targetKey, revisionHint }) => {
            const flagged = targetKey === `addon:${target.id}`;
            const score = flagged ? 0.94 : 0.01;
            return {
              targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey,
                revisionHint,
                flagged,
                decisionSource: flagged ? ('model_direct_flag' as const) : ('model_safe' as const),
                evaluatedScore: score,
                probabilities: { prob: score, goreProb: 0.01, nsfwProb: flagged ? 0.94 : 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: flagged,
                sensitiveImageIndices: flagged ? [0] : [],
                evaluatedImageIndices: flagged ? [0] : [],
                complete: true,
                evaluatedAt,
              },
            };
          }),
        };
      }
      if (cmd === 'get_game_instance_status') return createDefaultGameInstanceStatus();
      return structuredClone(snapshot);
    });

    render(<App />);
    const workspace = within(screen.getByRole('main'));
    expect(await workspace.findByText('Local Custom Soundboard')).toBeTruthy();

    await waitFor(() => expect(workspace.queryByText('Tactical M4A1 SOPMOD')).toBeNull());
    fireEvent.click(workspace.getByRole('combobox', { name: 'Content' }));
    const listbox = await screen.findByRole('listbox');
    expect(within(listbox).queryByText('Pump Shotgun')).toBeNull();
    expect(within(listbox).queryByText('Silenced SMG')).toBeNull();
    expect(within(listbox).getByText('Rochelle')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Searching by the hidden addon's tag alias must NOT match it or leak via filteredOutCount
    const searchInput = workspace.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: '木喷' } });
    expect(workspace.queryByText('Tactical M4A1 SOPMOD')).toBeNull();
    expect(workspace.queryByText(/filtered/i)).toBeNull();
    fireEvent.change(searchInput, { target: { value: '' } });

    // Show filtered cards and reveal the blurred card: its tags become searchable and clickable without hiding it
    fireEvent.click(await workspace.findByRole('button', { name: /1 filtered/i }));
    fireEvent.click(await workspace.findByRole('button', { name: /click to show text/i }));
    expect(await workspace.findByText('Tactical M4A1 SOPMOD')).toBeTruthy();

    fireEvent.change(searchInput, { target: { value: '木喷' } });
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    fireEvent.change(searchInput, { target: { value: '' } });

    fireEvent.click(workspace.getByRole('button', { name: 'Filter by tag: Pump Shotgun' }));
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();

    // Detail sheet renders tags read-only when the addon is hidden in default Library browse
    fireEvent.click(workspace.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }));
    const detailSheet = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    expect(within(detailSheet).getByText('Pump Shotgun')).toBeTruthy();
    expect(
      within(detailSheet).queryByRole('button', { name: 'Filter by tag: Pump Shotgun' }),
    ).toBeNull();
  });
});
