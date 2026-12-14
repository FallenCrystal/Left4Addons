// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type {
  AddonSummary,
  ClientFilterConfig,
  ExclusionDisplayLevel,
  FilterExclusionRecord,
  FilterItemVerdict,
  WorkshopItemRecord,
} from '../api/ipc';
import { en } from '../i18n/en';
import { zh } from '../i18n/zh';
import * as cf from './contentFilter';

const ISO = '2026-11-25T00:00:00Z';

function makeEnabledConfig(overrides: Partial<ClientFilterConfig> = {}): ClientFilterConfig {
  return { ...cf.createDefaultFilterConfig(), enabled: true, applyToLibrary: true, applyToWorkshop: true, ...overrides };
}

function makeFlaggedVerdict(overrides: Partial<FilterItemVerdict> = {}): FilterItemVerdict {
  return {
    targetKey: 'addon:ws:2814104912',
    flagged: true,
    decisionSource: 'model_direct_flag',
    evaluatedScore: 0.86,
    probabilities: { prob: 0.86, goreProb: 0.04, nsfwProb: 0.85, textProb: 0.08, titleProb: 0.05, descriptionProb: 0.08, imageProb: 0.85, perImageProbs: [0.85, 0.05] },
    textSensitive: false,
    titleSensitive: false,
    descriptionSensitive: false,
    imageSensitive: true,
    evaluatedImageIndices: [0, 1],
    sensitiveImageIndices: [0],
    complete: true,
    evaluatedAt: ISO,
    ...overrides,
  };
}

function makeAddon(overrides: Partial<AddonSummary> & { id: string }): AddonSummary {
  return {
    workshopId: overrides.id.startsWith('ws:') ? overrides.id.slice(3) : undefined,
    title: `Title ${overrides.id}`,
    installState: 'installed',
    enabled: true,
    fileSize: 1024,
    filesCount: 1,
    categories: ['Campaign'],
    maps: [],
    hasDummyBypass: false,
    remoteStatus: 'active',
    updateAvailable: false,
    addonInfo: {},
    ...overrides,
  };
}

function makeExclusion(displayLevel: ExclusionDisplayLevel, fingerprintValid = true, addonId = 'ws:2814104912'): FilterExclusionRecord {
  return {
    addonId,
    displayLevel,
    bindFingerprint: true,
    boundFingerprint: '9f8e7d6c5b4a3210',
    currentFingerprint: fingerprintValid ? '9f8e7d6c5b4a3210' : 'changed_hash_9999',
    fingerprintValid,
    createdAt: ISO,
    updatedAt: ISO,
  };
}

function flattenKeys(obj: Record<string, unknown>, prefix = ''): string[] {
  const keys: string[] = [];
  for (const [k, v] of Object.entries(obj)) {
    const next = prefix ? `${prefix}.${k}` : k;
    if (v && typeof v === 'object' && !Array.isArray(v)) keys.push(...flattenKeys(v as Record<string, unknown>, next));
    else keys.push(next);
  }
  return keys.sort();
}

describe('contentFilter pure resolution & calibration logic', () => {
  it('supports all 4 flagged card actions including blur_card click-once reveal while keeping image hidden', () => {
    const verdict = makeFlaggedVerdict({ imageSensitive: true, textSensitive: true, titleSensitive: true });

    const markOnly = cf.resolveCardFilterState({ config: makeEnabledConfig({ flaggedAction: 'mark_only' }), scope: 'library', verdict });
    expect(markOnly).toMatchObject({ hiddenCard: false, coverMode: 'none', blurWholeCard: false, redactTitle: false, showDiagnosticBadge: true });
    expect(cf.formatDiagnosticVerdictBadge(verdict, markOnly, { imageTag: 'IMG', textTag: 'TXT' })).toContain('P=0.86 · NSFW · [IMG][TXT]');

    const hideImage = cf.resolveCardFilterState({ config: makeEnabledConfig({ flaggedAction: 'hide_image', subdivideModalities: true }), scope: 'library', verdict });
    expect(hideImage).toMatchObject({ coverMode: 'hide', redactTitle: true, blurWholeCard: false, hiddenCard: false });

    const blurCfg = makeEnabledConfig({ flaggedAction: 'blur_card' });
    expect(cf.resolveCardFilterState({ config: blurCfg, scope: 'workshop', verdict, revealed: false }))
      .toMatchObject({ blurWholeCard: true, isBlurCardRevealed: false, coverMode: 'hide', redactTitle: false });
    expect(cf.resolveCardFilterState({ config: blurCfg, scope: 'workshop', verdict, revealed: true }))
      .toMatchObject({ blurWholeCard: false, isBlurCardRevealed: true, coverMode: 'hide', redactTitle: false, redactDescription: false });

    const hideCardCfg = makeEnabledConfig({ flaggedAction: 'hide_card' });
    expect(cf.resolveCardFilterState({ config: hideCardCfg, scope: 'library', verdict }).hiddenCard).toBe(true);
    expect(cf.resolveCardFilterState({ config: hideCardCfg, scope: 'library', verdict, forceShowHiddenCards: true }))
      .toMatchObject({ hiddenCard: false, blurWholeCard: true });
  });

  it('distinguishes image-only vs pure-text sensitive items when subdivideModalities is enabled vs disabled', () => {
    const pureTextVerdict = makeFlaggedVerdict({
      imageSensitive: false, textSensitive: true, titleSensitive: true, descriptionSensitive: true, sensitiveImageIndices: [],
    });

    expect(cf.resolveCardFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_image', subdivideModalities: true }),
      scope: 'workshop', verdict: pureTextVerdict,
    })).toMatchObject({ coverMode: 'none', redactTitle: true, redactDescription: true });

    expect(cf.resolveCardFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_image', subdivideModalities: false }),
      scope: 'workshop', verdict: pureTextVerdict, totalImages: 3,
    })).toMatchObject({
      imageSensitive: true, textSensitive: true, titleSensitive: true, descriptionSensitive: true,
      coverMode: 'hide', redactTitle: true, redactDescription: true, sensitiveImageIndices: [0, 1, 2],
    });

    expect(cf.resolveCardFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_image', subdivideModalities: false }),
      scope: 'library',
      verdict: makeFlaggedVerdict({ imageSensitive: true, textSensitive: false, titleSensitive: false, descriptionSensitive: false }),
    })).toMatchObject({ imageSensitive: true, textSensitive: true, redactTitle: true, redactDescription: true });
  });

  it('prevents raw cover flash while evaluation is pending and clears pending state once evaluated', () => {
    expect(cf.resolveCardFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_image' }), scope: 'workshop', verdict: undefined, hasTargetFailed: false, hasContent: true,
    })).toMatchObject({ pendingEvaluation: true, coverMode: 'hide', blurWholeCard: false });

    expect(cf.resolveCardFilterState({
      config: makeEnabledConfig({ flaggedAction: 'blur_card' }), scope: 'library', verdict: undefined, hasTargetFailed: false, hasContent: true,
    })).toMatchObject({ pendingEvaluation: true, coverMode: 'hide', blurWholeCard: true });

    const pendingDetail = cf.resolveDetailFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_card' }), scope: 'workshop', verdict: undefined, hasTargetFailed: false, hasContent: true,
    });
    expect(pendingDetail).toMatchObject({ pendingEvaluation: true, coverMode: 'hide' });
    expect([pendingDetail.imageModeAt(0), pendingDetail.imageModeAt(2)]).toEqual(['hide', 'hide']);

    const lookupSafe = cf.resolveLookupVerdict('workshop:999', { verdicts: {}, evaluatedRevisions: { 'workshop:999': 'rev1' } });
    expect(lookupSafe).toBeNull();
    expect(cf.resolveCardFilterState({
      config: makeEnabledConfig({ flaggedAction: 'blur_card' }), scope: 'workshop', verdict: lookupSafe,
    })).toMatchObject({ pendingEvaluation: false, coverMode: 'none', blurWholeCard: false });

    expect(cf.resolveCardFilterState({
      config: makeEnabledConfig({ flaggedAction: 'blur_card' }), scope: 'library', verdict: undefined, hasTargetFailed: true, hasContent: true,
    })).toMatchObject({ pendingEvaluation: false, failureDisplay: 'notice', flagged: false, coverMode: 'hide', blurWholeCard: true });

    const failedDetail = cf.resolveDetailFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_image' }), scope: 'workshop', verdict: undefined, hasTargetFailed: true, hasContent: true,
    });
    expect(failedDetail).toMatchObject({ pendingEvaluation: false, failureDisplay: 'notice', flagged: false, coverMode: 'blur' });
    expect(failedDetail.imageModeAt(0)).toBe('blur');
  });

  it('hides failed cards only when they are configured to follow the hide-card action', () => {
    const options = { scope: 'library' as const, verdict: makeFlaggedVerdict({ complete: false }) };
    const config = makeEnabledConfig({ flaggedAction: 'hide_card' });
    expect(cf.resolveCardFilterState({ ...options, config })).toMatchObject({ flagged: false, hiddenCard: false, blurWholeCard: true, failureDisplay: 'notice' });

    const asFlagged = makeEnabledConfig({ flaggedAction: 'hide_card', failureDisplay: 'as_flagged' });
    expect(cf.resolveCardFilterState({ ...options, config: asFlagged })).toMatchObject({ flagged: false, hiddenCard: true, failureDisplay: 'as_flagged' });
    expect(cf.resolveCardFilterState({ ...options, config: asFlagged, forceShowHiddenCards: true })).toMatchObject({ hiddenCard: false, blurWholeCard: true });
  });

  it('enforces image-only blurring in Detail view, maps evaluatedImageIndices to original gallery slots, and blurs unscanned or failed-to-load slots', () => {
    const galleryVerdict = makeFlaggedVerdict({
      imageSensitive: true, textSensitive: true, titleSensitive: true, descriptionSensitive: true,
      evaluatedImageIndices: [0, 1], sensitiveImageIndices: [1],
      probabilities: { prob: 0.91, goreProb: 0.9, nsfwProb: 0.02, perImageProbs: [0.03, 0.9] },
    });

    const detailSubdivided = cf.resolveDetailFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_card', subdivideModalities: true }),
      scope: 'workshop', verdict: galleryVerdict, totalImages: 4,
    });
    expect(detailSubdivided).toMatchObject({ flagged: true, redactText: false, coverMode: 'none' });
    expect([0, 1, 2, 3].map(detailSubdivided.imageModeAt)).toEqual(['none', 'blur', 'blur', 'blur']);

    const sparseSlotVerdict = makeFlaggedVerdict({
      imageSensitive: true, evaluatedImageIndices: [1, 2], sensitiveImageIndices: [2],
      probabilities: { prob: 0.92, goreProb: 0.91, nsfwProb: 0.03, perImageProbs: [0.02, 0.91] },
    });
    const detailSparseSlots = cf.resolveDetailFilterState({
      config: makeEnabledConfig({ flaggedAction: 'blur_card', subdivideModalities: true }),
      scope: 'workshop', verdict: sparseSlotVerdict, totalImages: 4,
    });
    expect(detailSparseSlots.coverMode).toBe('blur');
    expect([0, 1, 2, 3].map(detailSparseSlots.imageModeAt)).toEqual(['blur', 'none', 'blur', 'blur']);

    const detailCoarse = cf.resolveDetailFilterState({
      config: makeEnabledConfig({ flaggedAction: 'hide_card', subdivideModalities: false }),
      scope: 'workshop', verdict: galleryVerdict, totalImages: 4,
    });
    expect(detailCoarse).toMatchObject({ redactText: false, coverMode: 'blur' });
    expect([0, 1, 2, 3].map(detailCoarse.imageModeAt)).toEqual(['blur', 'blur', 'blur', 'blur']);
  });

  it('applies all 5 progressive Library Exclusion display levels (even when filter.enabled is false) and invalidates when fingerprintValid is false', () => {
    const verdict = makeFlaggedVerdict();
    const config = makeEnabledConfig({ flaggedAction: 'hide_card' });
    const disabledConfig = makeEnabledConfig({ enabled: false, applyToLibrary: false, flaggedAction: 'hide_card' });

    const expectedByLevel: Array<[ExclusionDisplayLevel, { coverMode: string; redactTitle: boolean; redactMeta: boolean; detailRedactText: boolean }]> = [
      ['normal', { coverMode: 'none', redactTitle: false, redactMeta: false, detailRedactText: false }],
      ['lazy_load', { coverMode: 'lazy', redactTitle: false, redactMeta: false, detailRedactText: false }],
      ['blur_image', { coverMode: 'blur', redactTitle: false, redactMeta: false, detailRedactText: false }],
      ['hide_image', { coverMode: 'hide', redactTitle: false, redactMeta: false, detailRedactText: false }],
      ['hide_text', { coverMode: 'hide', redactTitle: true, redactMeta: true, detailRedactText: true }],
    ];

    for (const [level, expected] of expectedByLevel) {
      const excl = makeExclusion(level, true);
      for (const cfg of [config, disabledConfig]) {
        expect(cf.resolveCardFilterState({ config: cfg, scope: 'library', verdict, exclusion: excl }))
          .toMatchObject({ exclusionActive: true, exclusionInvalidated: false, hiddenCard: false, flagged: false, coverMode: expected.coverMode, redactTitle: expected.redactTitle, redactMeta: expected.redactMeta });
        expect(cf.resolveDetailFilterState({ config: cfg, scope: 'library', verdict, exclusion: excl }))
          .toMatchObject({ exclusionActive: true, coverMode: expected.coverMode, mapCoverMode: expected.coverMode, redactText: expected.detailRedactText });
      }
    }

    const invalidExcl = makeExclusion('normal', false);
    expect(cf.resolveCardFilterState({ config, scope: 'library', verdict, exclusion: invalidExcl }))
      .toMatchObject({ exclusionActive: false, exclusionInvalidated: true, flagged: true, hiddenCard: true });
    expect(cf.resolveDetailFilterState({ config, scope: 'library', verdict, exclusion: invalidExcl }))
      .toMatchObject({ exclusionActive: false, exclusionInvalidated: true, flagged: true, coverMode: 'blur', redactText: false });
  });

  it('omits bundle.coverImage when owned by a hiddenCard member or unverified, and enforces the owning visible member filterMode', () => {
    const maps = [{ code: 'c1m1', name: 'Chapter 1' }];
    const memberWithCover = makeAddon({ id: 'ws:100', maps, coverImage: 'https://img.example.com/member100.jpg' });
    const safeMemberWithoutCover = makeAddon({ id: 'ws:200', maps });
    const hiddenOwnerMember = makeAddon({ id: 'ws:300', maps, coverImage: 'https://img.example.com/hidden_nsfw.jpg' });
    const visibleOwnerMember = makeAddon({ id: 'ws:400', maps, coverImage: 'https://img.example.com/visible_blurred.jpg' });

    const flaggedVerdict100 = makeFlaggedVerdict({ targetKey: 'addon:ws:100', imageSensitive: true, textSensitive: true, titleSensitive: true });
    const hiddenVerdict300 = makeFlaggedVerdict({ targetKey: 'addon:ws:300', imageSensitive: true });

    expect(cf.resolveBundleCoverPresentation(
      [memberWithCover],
      { filterConfig: makeEnabledConfig({ flaggedAction: 'hide_image', subdivideModalities: true }), verdicts: { 'addon:ws:100': flaggedVerdict100 }, evaluatedRevisions: { 'addon:ws:100': 'r1' }, exclusionsByAddonId: new Map() },
      { allMembers: [memberWithCover], bundleCoverImage: 'https://img.example.com/explicit_bundle_cover.jpg' },
    )).toMatchObject({ coverMode: 'hide', redactTitle: true });

    expect(cf.resolveBundleCoverPresentation(
      [memberWithCover, safeMemberWithoutCover],
      { filterConfig: makeEnabledConfig({ flaggedAction: 'hide_image' }), verdicts: { 'addon:ws:100': flaggedVerdict100 }, failedTargetKeys: new Set(['addon:ws:200']), exclusionsByAddonId: new Map() },
    )).toMatchObject({ ownerMember: memberWithCover, coverMode: 'hide', failureDisplay: 'notice', coverEvaluation: { pendingEvaluation: false, failureDisplay: undefined } });

    const presHiddenOwner = cf.resolveBundleCoverPresentation(
      [safeMemberWithoutCover],
      { filterConfig: makeEnabledConfig({ flaggedAction: 'hide_card' }), verdicts: { 'addon:ws:300': hiddenVerdict300 }, evaluatedRevisions: { 'addon:ws:200': 'r1', 'addon:ws:300': 'r1' }, exclusionsByAddonId: new Map() },
      { allMembers: [hiddenOwnerMember, safeMemberWithoutCover], bundleCoverImage: 'https://img.example.com/hidden_nsfw.jpg' },
    );
    expect(presHiddenOwner.src).toBeUndefined();
    expect(presHiddenOwner.fallbackSrc).toBeUndefined();

    const presUnverified = cf.resolveBundleCoverPresentation(
      [safeMemberWithoutCover],
      { filterConfig: makeEnabledConfig({ flaggedAction: 'hide_card' }), verdicts: {}, evaluatedRevisions: { 'addon:ws:200': 'r1' }, exclusionsByAddonId: new Map() },
      { allMembers: [safeMemberWithoutCover], bundleCoverImage: 'https://img.example.com/orphan_unverified.jpg' },
    );
    expect(presUnverified.src).toBeUndefined();
    expect(presUnverified.fallbackSrc).toBeUndefined();

    const presVisibleOwner = cf.resolveBundleCoverPresentation(
      [safeMemberWithoutCover],
      { filterConfig: makeEnabledConfig({ enabled: false }), verdicts: {}, evaluatedRevisions: {}, exclusionsByAddonId: new Map([['ws:400', makeExclusion('blur_image', true, 'ws:400')]]) },
      { allMembers: [visibleOwnerMember, safeMemberWithoutCover], bundleCoverImage: 'https://img.example.com/visible_blurred.jpg' },
    );
    expect(presVisibleOwner).toMatchObject({ src: 'https://img.example.com/visible_blurred.jpg', coverMode: 'blur' });
    expect(presVisibleOwner.ownerMember?.id).toBe('ws:400');

    const hiddenAuthor = { ...memberWithCover, id: 'ws:2814104912', author: 'Redacted author' };
    const publicAuthor = { ...safeMemberWithoutCover, author: 'Visible author' };
    const authorCtx = { filterConfig: makeEnabledConfig(), verdicts: {}, exclusionsByAddonId: new Map([[hiddenAuthor.id, makeExclusion('hide_text')]]) };
    expect(cf.resolveBundleCoverPresentation([hiddenAuthor, publicAuthor], authorCtx).author).toBe('Visible author');
    expect(cf.resolveBundleCoverPresentation([hiddenAuthor, safeMemberWithoutCover], authorCtx).author).toBeUndefined();

    const withFallback = {
      ...memberWithCover, workshopTitle: 'Workshop title', addonTitle: 'VPK title',
      currentFileName: 'Alternate filename.vpk.disabled', localCoverImage: 'local-cover.jpg',
    };
    const target = cf.buildAddonFilterTarget(withFallback);
    expect(target.title.split('\n')).toEqual(['Workshop title', 'VPK title', withFallback.title, 'Alternate filename']);
    expect(cf.buildAddonRevisionHint({ ...withFallback, addonTitle: 'Changed title' })).not.toBe(target.revisionHint);
    expect(target.imageSources).toEqual([withFallback.coverImage, withFallback.localCoverImage]);

    const safe = makeFlaggedVerdict({ targetKey: target.targetKey, revisionHint: target.revisionHint, flagged: false, evaluatedImageIndices: [0] });
    const coverCtx = { ...authorCtx, verdicts: { [target.targetKey]: safe } };
    expect(cf.getFilteredAddonFallbackCover(withFallback, coverCtx)).toBeUndefined();
    safe.evaluatedImageIndices = [0, 1];
    expect(cf.getFilteredAddonFallbackCover(withFallback, coverCtx)).toBe(withFallback.localCoverImage);
  });

  it('deduplicates Workshop gallery URLs and computes canonical pol_<32hex> policy signatures', () => {
    const workshopTarget: WorkshopItemRecord = {
      workshopId: '1', fileType: 'item', status: 'active', title: 'Gallery Test', description: 'English description',
      previewUrl: 'https://img.example.com/0.jpg',
      previews: [
        { url: 'https://img.example.com/0.jpg', previewType: 0 },
        { url: 'https://img.example.com/1.jpg', previewType: 0 },
        { youtubeVideoId: 'yt123', previewType: 1 },
        { url: 'https://img.example.com/2.jpg', previewType: 0 },
      ],
      tags: [], dependencies: [], collectionChildren: [], source: 'catalog_server', fetchedAt: ISO,
    };
    expect(cf.collectWorkshopImageUrls(workshopTarget)).toEqual([
      'https://img.example.com/0.jpg', 'https://img.example.com/1.jpg', 'https://img.example.com/2.jpg',
    ]);
    const evaluated = cf.buildWorkshopFilterTarget(workshopTarget);
    const verdict = makeFlaggedVerdict({ targetKey: evaluated.targetKey, revisionHint: evaluated.revisionHint });
    const lookup = { verdicts: { [evaluated.targetKey]: verdict } };
    expect(cf.resolveWorkshopVerdict(workshopTarget, lookup)).toBe(verdict);
    expect(cf.resolveWorkshopVerdict({ ...workshopTarget, description: '新描述' }, lookup)).toBeUndefined();
    expect(cf.resolveWorkshopVerdict({ ...workshopTarget, tags: ['Campaign'] }, lookup)).toBeUndefined();

    const sig1 = cf.computeFilterPolicySignature(makeEnabledConfig({ flaggedAction: 'blur_card' }));
    expect(sig1).toMatch(/^pol_[0-9a-f]{32}$/);
    expect(sig1).toBe(cf.computeFilterPolicySignature(makeEnabledConfig({ flaggedAction: 'hide_image' })));
    expect(sig1).not.toBe(cf.computeFilterPolicySignature(makeEnabledConfig({ flagThreshold: 0.55 })));
  });

  it('redacts pending and failed unrevealed titles under blur_card/hide_card and preserves mixed bundle blur', () => {
    const blurCfg = makeEnabledConfig({ flaggedAction: 'blur_card' });
    const pendingAddon = makeAddon({ id: 'addon-pending', workshopId: '991001', title: 'Unverified Sensitive Title' });
    const flaggedAddon = makeAddon({ id: 'addon-flagged', workshopId: '991002', title: 'Confirmed Flagged Title', coverImage: 'https://img.example.com/flagged.jpg' });
    const flaggedVerdict = makeFlaggedVerdict({ targetKey: cf.addonFilterKey(flaggedAddon.id), revisionHint: cf.buildAddonRevisionHint(flaggedAddon) });

    const pendingCtx = {
      filterConfig: blurCfg, verdicts: { [cf.addonFilterKey(flaggedAddon.id)]: flaggedVerdict },
      exclusionsByAddonId: new Map(), revealedCardIds: new Set<string>(), failedTargetKeys: new Set<string>(),
    };
    expect(cf.getAddonSearchRedaction(pendingAddon, pendingCtx)).toEqual({ redactTitle: true, redactDescription: true, redactMeta: true, redactTags: true });
    expect(cf.isAddonTitleRedacted(pendingAddon, pendingCtx)).toBe(true);
    expect(cf.isWorkshopKeyTitleRedacted('991009', 'Pending Workshop Title', pendingCtx)).toBe(true);

    const failedCtx = { ...pendingCtx, failedTargetKeys: new Set([cf.addonFilterKey(pendingAddon.id), cf.workshopFilterKey('991009')]) };
    expect(cf.isAddonTitleRedacted(pendingAddon, failedCtx)).toBe(true);
    expect(cf.isWorkshopKeyTitleRedacted('991009', 'Failed Workshop Title', failedCtx)).toBe(true);

    const revealedFailedCtx = { ...failedCtx, revealedCardIds: new Set([cf.addonFilterKey(pendingAddon.id), cf.workshopFilterKey('991009')]) };
    expect(cf.isAddonTitleRedacted(pendingAddon, revealedFailedCtx)).toBe(false);
    expect(cf.isWorkshopKeyTitleRedacted('991009', 'Failed Workshop Title', revealedFailedCtx)).toBe(false);

    expect(cf.resolveBundleCoverPresentation([flaggedAddon, pendingAddon], pendingCtx))
      .toMatchObject({ blurWholeCard: true, pendingEvaluation: true, coverMode: 'hide' });

    expect(cf.resolveBundleCoverPresentation([flaggedAddon, pendingAddon], {
      ...failedCtx,
      verdicts: { [cf.addonFilterKey(flaggedAddon.id)]: { ...flaggedVerdict, flagged: false } },
    })).toMatchObject({ blurWholeCard: false, coverMode: 'none', redactTitle: true, failureDisplay: 'notice' });
  });

  it('handles optional lookup sets and linked workshop/library redaction transitions safely', () => {
    const blurCfg = makeEnabledConfig({ flaggedAction: 'blur_card' });
    const minimalCtx = { filterConfig: blurCfg, verdicts: {}, exclusionsByAddonId: new Map() };
    expect(cf.isWorkshopKeyTitleRedacted('992001', 'Pending Title', minimalCtx)).toBe(true);

    const downloadedAddon = makeAddon({
      id: 'ws:992001', workshopId: '992001', title: 'Verified Safe Mod', workshopTitle: 'Verified Safe Mod',
      addonTitle: 'Verified Safe Mod', primaryDir: 'workshop', categories: [], contentHash: 'hash-v1',
    });
    const safeWsVerdict = makeFlaggedVerdict({
      targetKey: cf.workshopFilterKey('992001'), flagged: false, decisionSource: 'model_safe', evaluatedScore: 0.02,
      probabilities: { prob: 0.02, goreProb: 0.01, nsfwProb: 0.01 },
      imageSensitive: false, evaluatedImageIndices: [], sensitiveImageIndices: [],
    });
    const downloadCtx = { ...minimalCtx, verdicts: { [cf.workshopFilterKey('992001')]: safeWsVerdict } };
    expect(cf.isLinkedWorkshopTitleRedacted('992001', downloadedAddon, 'Verified Safe Mod', downloadCtx, { transferKind: 'download' })).toBe(false);
    expect(cf.isLinkedWorkshopTitleRedacted('992001', downloadedAddon, 'Different VPK Title', downloadCtx, { transferKind: 'download' })).toBe(true);

    const wsOnlyCtx = { filterConfig: { ...blurCfg, applyToLibrary: false, applyToWorkshop: true }, verdicts: {}, exclusionsByAddonId: new Map() };
    expect(cf.isLinkedWorkshopTitleRedacted('992001', downloadedAddon, 'Verified Safe Mod', wsOnlyCtx)).toBe(true);

    const updateCtx = {
      ...minimalCtx,
      verdicts: { [cf.addonFilterKey(downloadedAddon.id)]: { ...safeWsVerdict, targetKey: cf.addonFilterKey(downloadedAddon.id), revisionHint: 'v2:old-hash-revision' } },
    };
    expect(cf.isLinkedWorkshopTitleRedacted('992001', downloadedAddon, 'Verified Safe Mod', updateCtx, { transferKind: 'update' })).toBe(true);

    const safeLocalOnlyCtx = {
      ...minimalCtx,
      verdicts: { [cf.addonFilterKey(downloadedAddon.id)]: { ...safeWsVerdict, targetKey: cf.addonFilterKey(downloadedAddon.id), revisionHint: cf.buildAddonRevisionHint(downloadedAddon) } },
    };
    expect(cf.isLinkedWorkshopTitleRedacted('992001', downloadedAddon, 'Verified Safe Mod', safeLocalOnlyCtx)).toBe(false);
    expect(cf.isLinkedWorkshopTitleRedacted('992001', downloadedAddon, 'Unverified Upstream Renamed Title', safeLocalOnlyCtx)).toBe(true);

    for (const hasTargetFailed of [false, true]) {
      expect(cf.resolveCardFilterState({
        config: { ...blurCfg, flaggedAction: 'hide_image' }, scope: 'workshop', verdict: undefined, hasTargetFailed, hasContent: true,
      })).toMatchObject({ redactTitle: true, redactDescription: true });
    }
  });

  it('shields pending/failed detail text, rejects stale library verdict revisions, redacts mixed/hidden sensitive bundle titles, and computes deterministic v6 policy signatures', () => {
    const cfgBlur = makeEnabledConfig({ flaggedAction: 'blur_card', subdivideModalities: true });
    const cfgHideImage = makeEnabledConfig({ flaggedAction: 'hide_image', subdivideModalities: true });
    const cfgHideCard = makeEnabledConfig({ flaggedAction: 'hide_card', subdivideModalities: true });

    const pendingDetail = cf.resolveDetailFilterState({ config: cfgBlur, scope: 'library', verdict: undefined, hasTargetFailed: false, hasContent: true });
    expect(pendingDetail).toMatchObject({ pendingEvaluation: true, redactText: true });
    expect(cf.resolveDetailFilterState({ config: cfgHideImage, scope: 'library', verdict: undefined, hasTargetFailed: true, hasContent: true, revealed: false }).redactText).toBe(true);
    expect(cf.resolveDetailFilterState({ config: cfgBlur, scope: 'library', verdict: undefined, hasTargetFailed: true, hasContent: true, revealed: true }).redactText).toBe(false);

    const updatedAddon = makeAddon({ id: 'ws:881100', title: 'Updated Sensitive Mod', author: 'Sensitive Author', contentHash: 'new-hash-v2' });
    const staleCtx = {
      filterConfig: cfgBlur,
      verdicts: { [cf.addonFilterKey(updatedAddon.id)]: makeFlaggedVerdict({ targetKey: cf.addonFilterKey(updatedAddon.id), revisionHint: 'v2:stale-old-revision', flagged: false }) },
      evaluatedRevisions: { [cf.addonFilterKey(updatedAddon.id)]: 'v2:stale-old-revision' },
      exclusionsByAddonId: new Map(),
    };
    expect(cf.isAddonTitleRedacted(updatedAddon, staleCtx)).toBe(true);
    expect(cf.getAddonSearchRedaction(updatedAddon, staleCtx).redactMeta).toBe(true);

    const part1Flagged = { ...updatedAddon, id: 'ws:881101', workshopId: '881101', title: 'Explicit Campaign Part 1', contentHash: 'p1-hash' };
    const part2Safe = { ...updatedAddon, id: 'ws:881102', workshopId: '881102', title: 'Companion Texture Pack', contentHash: 'p2-hash' };
    const bundleVerdicts = {
      [cf.addonFilterKey(part1Flagged.id)]: makeFlaggedVerdict({ targetKey: cf.addonFilterKey(part1Flagged.id), revisionHint: cf.buildAddonRevisionHint(part1Flagged), flagged: true, textSensitive: true, titleSensitive: true, imageSensitive: false }),
      [cf.addonFilterKey(part2Safe.id)]: makeFlaggedVerdict({ targetKey: cf.addonFilterKey(part2Safe.id), revisionHint: cf.buildAddonRevisionHint(part2Safe), flagged: false }),
    };
    expect(cf.resolveBundleCoverPresentation([part1Flagged, part2Safe], { filterConfig: cfgHideImage, verdicts: bundleVerdicts, exclusionsByAddonId: new Map() }, { allMembers: [part1Flagged, part2Safe], bundleName: 'Explicit Campaign' }).redactTitle).toBe(true);
    expect(cf.resolveBundleCoverPresentation([part2Safe], { filterConfig: cfgHideCard, verdicts: bundleVerdicts, exclusionsByAddonId: new Map() }, { allMembers: [part1Flagged, part2Safe], bundleName: 'Explicit Campaign' }).redactTitle).toBe(true);
    expect(cf.resolveBundleCoverPresentation([part2Safe], { filterConfig: cfgHideCard, verdicts: bundleVerdicts, exclusionsByAddonId: new Map() }, { allMembers: [part1Flagged, part2Safe], bundleName: 'Companion Texture Pack' }).redactTitle).toBe(false);

    const sigBase = cf.computeFilterPolicySignature(makeEnabledConfig({ localCommand: 'python l4filter.py --stdio', localWorkingDir: null, maxImages: 2 }));
    expect(cf.computeFilterPolicySignature(makeEnabledConfig({ localCommand: '  python l4filter.py --stdio  ', localWorkingDir: '   ', maxImages: 2 }))).toBe(sigBase);
    expect(cf.computeFilterPolicySignature(makeEnabledConfig({ localCommand: 'python l4filter.py --stdio --vision-provider cuda', localWorkingDir: null, maxImages: 2 }))).not.toBe(sigBase);
    expect(cf.computeFilterPolicySignature(makeEnabledConfig({ localCommand: 'python l4filter.py --stdio', localWorkingDir: '/opt/Left4Filters/deploy', maxImages: 2 }))).not.toBe(sigBase);
    expect(cf.computeFilterPolicySignature(makeEnabledConfig({ localCommand: 'python l4filter.py --stdio', localWorkingDir: null, maxImages: 4 }))).not.toBe(sigBase);

    expect(cf.computeFilterPolicySignature(makeEnabledConfig({
      localCommand: '"C:\\工具\\Left4Filters\\python.exe" "C:\\数据\\l4filter.py" --stdio',
      localWorkingDir: 'C:\\工具\\Left4Filters\\deploy',
      maxImages: 4, scoreTarget: 'max_category', enableDirectFlag: true, flagThreshold: 0.65, subdivideModalities: true, modalityThreshold: 0.45,
    }))).toBe('pol_45337b612a6f65a08ca286c5c447ea32');

    expect(cf.getAddonSearchRedaction(updatedAddon, { filterConfig: cfgHideImage, verdicts: {}, exclusionsByAddonId: new Map() }))
      .toEqual({ redactTitle: true, redactDescription: true, redactMeta: true, redactTags: true });
  });

  it('maintains 1:1 translation key parity between zh and en dictionaries', () => {
    expect(flattenKeys(zh)).toEqual(flattenKeys(en));
  });
});
