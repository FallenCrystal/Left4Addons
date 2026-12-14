import type { AddonSummary, DashboardSnapshot, MapEntry, WorkshopItemRecord } from '../ipc';
import { computeFilterPolicySignature, createDefaultFilterConfig } from '../../utils/contentFilter';

const PREVIEW_LOADING_DIR = '/SteamLibrary/steamapps/common/Left 4 Dead 2/left4dead2/addons';
const PREVIEW_WORKSHOP_DIR = `${PREVIEW_LOADING_DIR}/workshop`;
const PREVIEW_FETCHED_AT = '2026-11-20T00:00:00Z';

function catalogItem(
  item: Pick<
    WorkshopItemRecord,
    'workshopId' | 'title' | 'description' | 'creatorSteamId' | 'creatorName' | 'timeCreated' | 'timeUpdated' | 'tags' | 'subscriptions' | 'favorites'
  > &
    Partial<WorkshopItemRecord>,
): WorkshopItemRecord {
  return {
    fileType: 'item',
    status: 'active',
    dependencies: [],
    collectionChildren: [],
    source: 'catalog_server',
    fetchedAt: PREVIEW_FETCHED_AT,
    ...item,
  };
}

export const PREVIEW_CATALOG: WorkshopItemRecord[] = [
  catalogItem({
    workshopId: '2814104912',
    title: 'Chernobyl: Chapter One',
    description: 'Custom five-chapter survival campaign set in Pripyat.',
    creatorSteamId: '76561198011223344',
    creatorName: 'PripyatTeam',
    fileSize: 486_539_264,
    timeCreated: 1690000000,
    timeUpdated: 1762000000,
    tags: ['Campaigns', 'Maps'],
    dependencies: [{ workshopId: '2814105100', title: 'Chernobyl Assets Pack', required: true }],
    subscriptions: 342_180,
    favorites: 28_400,
  }),
  catalogItem({
    workshopId: '2814105100',
    title: 'Chernobyl Assets Pack',
    description: 'Shared textures and models required by Chernobyl campaigns.',
    creatorSteamId: '76561198011223344',
    creatorName: 'PripyatTeam',
    fileSize: 218_103_808,
    timeCreated: 1690000000,
    timeUpdated: 1761500000,
    tags: ['Campaigns', 'Maps'],
    subscriptions: 310_420,
    favorites: 14_200,
  }),
  catalogItem({
    workshopId: '3011942811',
    title: 'Yama Campaign Remastered',
    description: 'Japanese mountain temple campaign featuring custom weather and finale.',
    creatorSteamId: '76561198022334455',
    creatorName: 'Kuroda',
    fileSize: 312_475_648,
    timeCreated: 1701000000,
    timeUpdated: 1763100000,
    tags: ['Campaigns', 'Maps'],
    subscriptions: 518_920,
    favorites: 49_110,
  }),
  catalogItem({
    workshopId: '3120481120',
    title: 'Tactical M4A1 SOPMOD',
    description: 'High-fidelity weapon replacement with custom reload animations.',
    creatorSteamId: '76561198033445566',
    creatorName: 'Maverick',
    fileSize: 44_040_192,
    timeCreated: 1712000000,
    timeUpdated: 1762800000,
    tags: ['Weapons', 'Sounds'],
    subscriptions: 194_200,
    favorites: 16_300,
  }),
  catalogItem({
    workshopId: '3209812304',
    title: 'Minimalist HUD v3',
    description: 'Clean vector HUD with readable health bars and teammate indicators.',
    creatorSteamId: '76561198044556677',
    creatorName: 'UICraft',
    fileSize: 12_582_912,
    timeCreated: 1720000000,
    timeUpdated: 1763400000,
    tags: ['UI'],
    subscriptions: 267_500,
    favorites: 31_900,
  }),
  catalogItem({
    workshopId: '3350912881',
    title: 'Improved Bot AI Director',
    description: 'VScript enhancement for survivor bots pathfinding and medkit usage.',
    creatorSteamId: '76561198055667788',
    creatorName: 'ScriptLab',
    fileSize: 4_194_304,
    timeCreated: 1730000000,
    timeUpdated: 1763500000,
    tags: ['Scripts'],
    subscriptions: 412_000,
    favorites: 52_000,
  }),
  catalogItem({
    workshopId: '3410887766',
    title: 'Crimson Gore Dissolve FX',
    description: 'Extreme visceral dismemberment and gore shaders for infected closeups.',
    creatorSteamId: '76561198077889900',
    creatorName: 'ShaderForge',
    previewUrl:
      'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23263238"/></svg>#safe_cover',
    previews: [
      {
        previewId: 'p-gore-1',
        url: 'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23681818"/></svg>#gore_viscera_closeup',
        previewType: 0,
      },
      {
        previewId: 'p-safe-2',
        url: 'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%231f3a2e"/></svg>#safe_comparison',
        previewType: 0,
      },
    ],
    fileSize: 18_874_368,
    timeCreated: 1735000000,
    timeUpdated: 1763520000,
    tags: ['Infected'],
    subscriptions: 84_500,
    favorites: 9_120,
  }),
  catalogItem({
    workshopId: '3499001245',
    fileType: 'collection',
    title: 'Friday Coop Essential Pack',
    description: 'Curated co-op campaigns and QoL tweaks.',
    creatorSteamId: '76561198066778899',
    creatorName: 'NightSquad',
    timeCreated: 1738000000,
    timeUpdated: 1763550000,
    tags: ['Campaigns', 'UI'],
    collectionChildren: ['2814104912', '2814105100', '3011942811', '3350912881'],
    subscriptions: 42_100,
    favorites: 5_400,
  }),
];

const CATALOG_BY_ID = new Map(PREVIEW_CATALOG.map((item) => [item.workshopId, item]));

const CHERNOBYL_MAPS: MapEntry[] = [
  { code: 'l4d2_chernobyl_01', name: 'Outer Exclusion Zone' },
  { code: 'l4d2_chernobyl_02', name: 'Rail Yard' },
  { code: 'l4d2_chernobyl_03', name: 'Pripyat Suburbs' },
  { code: 'l4d2_chernobyl_04', name: 'Reactor Approach' },
  { code: 'l4d2_chernobyl_05', name: 'Sarcophagus Finale' },
];

type AddonOverrides = Partial<AddonSummary> & {
  id: string;
  categories: string[];
  contentTags: string[];
  filesCount: number;
};

function makeAddon(spec: AddonOverrides): AddonSummary {
  const cat = spec.workshopId ? CATALOG_BY_ID.get(spec.workshopId) : undefined;
  const title = spec.title ?? cat?.title ?? '';
  const addonTitle = spec.addonTitle ?? title;
  const author = spec.author ?? cat?.creatorName;
  const primaryDir = spec.installState === 'uninstalled_known' ? undefined : (spec.primaryDir ?? 'loading');
  const enabled = spec.enabled ?? true;
  const dirBase = primaryDir === 'workshop' ? PREVIEW_WORKSHOP_DIR : PREVIEW_LOADING_DIR;
  const currentFileName =
    spec.currentFileName ??
    (primaryDir === 'workshop' && spec.workshopId
      ? `${spec.workshopId}.vpk`
      : primaryDir === 'loading' && spec.workshopId
        ? `[${spec.workshopId}] ${title.replace(/[:\s]+/g, '_')}.vpk`
        : undefined);
  const currentPath =
    spec.currentPath ??
    (currentFileName
      ? `${dirBase}/${currentFileName}${primaryDir === 'loading' && !enabled && !currentFileName.endsWith('.disabled') ? '.disabled' : ''}`
      : undefined);

  const defaultInfo: Record<string, string> = { addontitle: addonTitle };
  if (author && spec.id.startsWith('ws:')) defaultInfo.addonauthor = author;
  if (spec.version && spec.installState !== 'uninstalled_known' && spec.remoteStatus !== 'removed' && spec.id.startsWith('ws:')) {
    defaultInfo.addonversion = spec.version;
  }

  return {
    id: spec.id,
    workshopId: spec.workshopId,
    title,
    addonTitle,
    workshopTitle: spec.workshopId ? (spec.workshopTitle ?? title) : spec.workshopTitle,
    author,
    version: spec.version,
    installState: spec.installState ?? 'installed',
    primaryDir,
    enabled,
    currentFileName,
    currentPath,
    contentHash: spec.contentHash,
    fileSize: spec.fileSize ?? cat?.fileSize ?? 0,
    filesCount: spec.filesCount,
    categories: spec.categories,
    contentTags: spec.contentTags,
    maps: spec.maps ?? [],
    ...(cat && cat.dependencies.length > 0 ? { dependencies: structuredClone(cat.dependencies) } : {}),
    hasDummyBypass: spec.hasDummyBypass ?? false,
    remoteStatus: spec.remoteStatus ?? 'active',
    localTimeUpdated:
      'localTimeUpdated' in spec
        ? spec.localTimeUpdated
        : spec.installState === 'uninstalled_known'
          ? undefined
          : cat?.timeUpdated,
    remoteTimeUpdated: 'remoteTimeUpdated' in spec ? spec.remoteTimeUpdated : cat?.timeUpdated,
    updateAvailable: spec.updateAvailable ?? false,
    addonInfo: spec.addonInfo ?? defaultInfo,
  };
}

export function createInitialSnapshot(): DashboardSnapshot {
  const filterConfig = {
    ...createDefaultFilterConfig(),
    localCommand: 'python /opt/Left4Filters/deploy/l4filter.py --stdio',
  };
  const collectionMeta = CATALOG_BY_ID.get('3499001245')!;

  return {
    hostOs: 'linux',
    config: {
      loadingDir: PREVIEW_LOADING_DIR,
      workshopDir: PREVIEW_WORKSHOP_DIR,
      gameExePath: null,
      gameLaunchArgs: '',
      inheritSteamLaunchArgs: true,
      enableHotplug: false,
      enableLiveHotplug: true,
      downloadConcurrency: 2,
      maxDownloadRetries: 3,
      enableDummyBypass: true,
      autoAdoptNewWorkshopDownloads: false,
      gameUpdateDummyPolicy: 'ask',
      disableSteamworksSdk: false,
      forceSteamworksSdkDownload: false,
      httpsOnly: true,
      catalogServerUrl: null,
      sourceOrder: ['catalog-server', 'steamworks-sdk', 'steam-web-api'],
      renameRules: {
        enableWorkshopIdPrefix: true,
        enableGroupPrefix: true,
        convertFullwidthToHalfwidth: true,
        replaceDots: true,
        cleanNonAscii: false,
        invalidCharReplace: 'underscore',
        maxFilenameLength: 0,
        enableRemoveDoubleSpaces: true,
        measureUtf8PathLimit: true,
      },
      addonNamePreference: 'workshop_title',
      collapseCampaignBundles: true,
      useIdiomaticWeaponNames: true,
      filter: filterConfig,
    },
    addons: [
      makeAddon({
        id: 'ws:2814104912',
        workshopId: '2814104912',
        version: '2.4',
        currentFileName: '[2814104912] Chernobyl_Chapter_One.vpk',
        contentHash: '9f8e7d6c5b4a3210fedcba9876543210',
        filesCount: 842,
        categories: ['Campaign', 'Map'],
        contentTags: ['content:campaign'],
        maps: structuredClone(CHERNOBYL_MAPS),
        hasDummyBypass: true,
        localTimeUpdated: 1760000000,
        updateAvailable: true,
        addonInfo: {
          addontitle: 'Chernobyl: Chapter One',
          addonauthor: 'PripyatTeam',
          addonversion: '2.4',
          addondescription: 'Five-chapter custom campaign set across the Chernobyl Exclusion Zone.',
          addonurl0: 'https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912',
          addoncontent_campaign: '1',
        },
      }),
      makeAddon({
        id: 'ws:2814105100',
        workshopId: '2814105100',
        version: '2.4',
        contentHash: '1a2b3c4d5e6f7890abcdef1234567890',
        filesCount: 1420,
        categories: ['Campaign'],
        contentTags: ['content:model', 'content:texture'],
        hasDummyBypass: true,
      }),
      makeAddon({
        id: 'ws:3011942811',
        workshopId: '3011942811',
        addonTitle: 'Yama',
        version: '3.1',
        contentHash: '4d5e6f7a8b9c0123456789abcdef0123',
        filesCount: 615,
        categories: ['Campaign', 'Map'],
        contentTags: ['content:campaign'],
        maps: [
          { code: 'l4d_yama_1', name: 'Kiyomizu Temple' },
          { code: 'l4d_yama_2', name: 'Forest Trail' },
          { code: 'l4d_yama_3', name: 'Village Bridge' },
          { code: 'l4d_yama_4', name: 'Cable Car Summit' },
        ],
        hasDummyBypass: true,
      }),
      makeAddon({
        id: 'ws:3120481120',
        workshopId: '3120481120',
        version: '1.2',
        enabled: false,
        contentHash: 'aa11bb22cc33dd44ee55ff6677889900',
        filesCount: 96,
        categories: ['Weapon', 'Audio'],
        contentTags: [
          'weapon:rifle_m16',
          'weapon:pump_shotgun',
          'weapon:smg_silenced',
          'content:model',
          'content:sound',
        ],
        hasDummyBypass: true,
      }),
      makeAddon({
        id: 'ws:3209812304',
        workshopId: '3209812304',
        version: '3.0',
        primaryDir: 'workshop',
        contentHash: 'bb22cc33dd44ee55ff66001122334455',
        filesCount: 48,
        categories: ['UI'],
        contentTags: ['content:ui'],
      }),
      makeAddon({
        id: 'ws:2991004512',
        workshopId: '2991004512',
        title: 'Legacy Rain Overhaul',
        author: 'StormFX',
        version: '1.0',
        contentHash: 'cc33dd44ee55ff6677889900aabbccdd',
        fileSize: 28_311_552,
        filesCount: 64,
        categories: ['Skin', 'Audio'],
        contentTags: ['content:particle', 'content:skybox', 'content:sound'],
        remoteStatus: 'removed',
        localTimeUpdated: 1740000000,
        remoteTimeUpdated: undefined,
      }),
      makeAddon({
        id: 'hash:7f6e5d4c3b2a1098',
        title: 'Local Custom Soundboard',
        author: 'Local',
        version: '1.0',
        enabled: false,
        currentFileName: 'local_custom_soundboard.vpk.disabled',
        contentHash: '7f6e5d4c3b2a10987f6e5d4c3b2a1098',
        fileSize: 9_437_184,
        filesCount: 22,
        categories: ['Audio'],
        contentTags: ['survivor:rochelle', 'infected:tank', 'content:sound', 'content:music'],
        remoteStatus: 'unknown',
      }),
      makeAddon({
        id: 'ws:3350912881',
        workshopId: '3350912881',
        version: '4.2',
        installState: 'uninstalled_known',
        enabled: false,
        filesCount: 15,
        categories: ['Script'],
        contentTags: ['content:vscript'],
      }),
    ],
    bundles: [
      {
        id: 'bundle_dep_2814104912',
        name: 'Chernobyl: Chapter One',
        kind: 'dependency_graph',
        locked: false,
        memberAddonIds: ['ws:2814104912', 'ws:2814105100'],
        maps: structuredClone(CHERNOBYL_MAPS),
      },
    ],
    collections: [
      {
        collectionId: collectionMeta.workshopId,
        title: collectionMeta.title,
        description: collectionMeta.description,
        autoSync: true,
        memberWorkshopIds: [...collectionMeta.collectionChildren],
        removedUpstreamIds: ['2991004512'],
        lastSyncedAt: '2026-11-20T00:10:00Z',
      },
    ],
    folders: [
      {
        id: 'fld-campaigns',
        parentId: null,
        name: 'Campaigns',
        mode: 'normal',
        color: '#2D6A4F',
        note: 'Custom multi-chapter campaigns',
        sortOrder: 0,
        addonIds: ['ws:2814104912', 'ws:2814105100'],
      },
      {
        id: 'fld-campaigns-featured',
        parentId: 'fld-campaigns',
        name: 'Featured Maps',
        mode: 'normal',
        color: '#3D6373',
        note: 'Top co-op picks',
        sortOrder: 0,
        addonIds: ['ws:3011942811'],
      },
      {
        id: 'fld-qol',
        parentId: null,
        name: 'QoL & Visuals',
        mode: 'normal',
        color: '#006399',
        note: 'HUD & utility tweaks',
        sortOrder: 1,
        addonIds: ['ws:3209812304'],
      },
      {
        id: 'fld-audio',
        parentId: null,
        name: 'Audio & Atmosphere (Random)',
        mode: 'single_random',
        color: '#964422',
        note: 'Mutually exclusive atmosphere & audio packs',
        sortOrder: 2,
        addonIds: ['ws:2991004512', 'hash:7f6e5d4c3b2a1098'],
      },
    ],
    profiles: [
      {
        id: 'prof-coop',
        name: 'Co-op Campaign',
        description: 'Campaigns + QoL',
        enabledAddonIds: ['ws:2814104912', 'ws:2814105100', 'ws:3011942811', 'ws:2991004512'],
      },
      {
        id: 'prof-vanilla',
        name: 'Vanilla+',
        description: 'Minimal audio & visuals',
        enabledAddonIds: ['hash:7f6e5d4c3b2a1098'],
      },
    ],
    loadPriority: {
      customOrderActive: false,
      orderedAddonIds: [
        'ws:2814104912',
        'ws:2814105100',
        'ws:3011942811',
        'ws:3209812304',
        'ws:2991004512',
        'ws:3120481120',
        'hash:7f6e5d4c3b2a1098',
      ],
      addonlistFound: true,
      addonlistOutOfSync: false,
      addonlistDisabledAddonIds: [],
    },
    openIssues: [
      {
        id: 'overwritten_2814104912@preview1',
        kind: 'dummy_overwritten_by_game_update',
        workshopId: '2814104912',
        addonId: 'ws:2814104912',
        loadingPath: `${PREVIEW_LOADING_DIR}/[2814104912] Chernobyl_Chapter_One.vpk`,
        workshopPath: `${PREVIEW_WORKSHOP_DIR}/2814104912.vpk`,
        summary: 'Workshop 2814104912 dummy overwritten by game update',
        recommendedAction: 'adopt_workshop_update',
        availableActions: [
          'adopt_workshop_update',
          'keep_local_and_regenerate_dummy',
          'keep_workshop_delete_loading',
          'ignore',
        ],
        resolved: false,
        detectedAt: '2026-11-20T00:15:00Z',
      },
      {
        id: 'new_ws_3209812304@preview2',
        kind: 'new_workshop_auto_download',
        workshopId: '3209812304',
        addonId: 'ws:3209812304',
        workshopPath: `${PREVIEW_WORKSHOP_DIR}/3209812304.vpk`,
        summary: 'New workshop addon 3209812304 detected',
        recommendedAction: 'import_to_loading_and_create_dummy',
        availableActions: ['import_to_loading_and_create_dummy', 'leave_in_workshop', 'ignore'],
        resolved: false,
        detectedAt: '2026-11-20T00:16:00Z',
      },
    ],
    tasks: [
      {
        id: 'task-sync-1',
        kind: 'sync',
        status: 'completed',
        targetId: 'workshop-sync',
        progressPercent: 100,
        message: '6 items',
        createdAt: '2026-11-20T00:10:00Z',
        updatedAt: '2026-11-20T00:10:04Z',
      },
    ],
    filterExclusions: [],
    cachedFilterVerdicts: [],
    filterPolicySignature: computeFilterPolicySignature(filterConfig),
  };
}
