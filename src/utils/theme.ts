export type ThemeMode = 'system' | 'light' | 'dark';
export type ThemeSeed = 'sage' | 'ocean' | 'terracotta' | 'violet';

export interface ThemePreference {
  mode: ThemeMode;
  seed: ThemeSeed;
}

export interface ThemePreferenceOptions {
  storageKey?: string;
  defaultMode?: ThemeMode;
  defaultSeed?: ThemeSeed;
}

const DEFAULT_STORAGE_KEY = 'l4a.v2.theme';

export const THEME_SEEDS: { id: ThemeSeed; swatch: string }[] = [
  { id: 'sage', swatch: '#2D6A4F' },
  { id: 'ocean', swatch: '#006399' },
  { id: 'terracotta', swatch: '#9A4522' },
  { id: 'violet', swatch: '#6750A4' },
];

function normalizeSeed(raw: unknown, fallback: ThemeSeed): ThemeSeed {
  return raw === 'sage' || raw === 'ocean' || raw === 'terracotta' || raw === 'violet'
    ? raw
    : fallback;
}

function normalizeMode(raw: unknown, fallback: ThemeMode): ThemeMode {
  return raw === 'light' || raw === 'dark' || raw === 'system' ? raw : fallback;
}

export function loadThemePreference(options?: ThemePreferenceOptions): ThemePreference {
  const storageKey = options?.storageKey ?? DEFAULT_STORAGE_KEY;
  const defaultMode = options?.defaultMode ?? 'system';
  const defaultSeed = options?.defaultSeed ?? 'sage';
  if (typeof window === 'undefined') {
    return { mode: defaultMode, seed: defaultSeed };
  }
  try {
    const raw = window.localStorage.getItem(storageKey);
    if (!raw) return { mode: defaultMode, seed: defaultSeed };
    if (raw === 'light' || raw === 'dark' || raw === 'system') {
      return { mode: raw, seed: defaultSeed };
    }
    const parsed = JSON.parse(raw) as Partial<ThemePreference>;
    return {
      mode: normalizeMode(parsed.mode, defaultMode),
      seed: normalizeSeed(parsed.seed, defaultSeed),
    };
  } catch {
    return { mode: defaultMode, seed: defaultSeed };
  }
}

export function resolveColorScheme(mode: ThemeMode): 'light' | 'dark' {
  if (mode === 'light' || mode === 'dark') return mode;
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return 'light';
}

export function applyThemePreference(
  pref: ThemePreference,
  storageKey = DEFAULT_STORAGE_KEY,
): 'light' | 'dark' {
  const resolved = resolveColorScheme(pref.mode);
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.theme = resolved;
    document.documentElement.dataset.seed = pref.seed;
    document.documentElement.style.colorScheme = resolved;
  }
  if (typeof window !== 'undefined') {
    try {
      window.localStorage.setItem(storageKey, JSON.stringify(pref));
    } catch {
      // Ignore storage quota errors in restricted webviews.
    }
  }
  return resolved;
}
