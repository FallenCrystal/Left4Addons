import { useCallback, useEffect, useState } from 'react';
import {
  applyThemePreference,
  loadThemePreference,
  resolveColorScheme,
  type ThemePreference,
  type ThemePreferenceOptions,
} from '../utils/theme';

export function useThemePreference(options?: ThemePreferenceOptions) {
  const storageKey = options?.storageKey;
  const [themePref, setThemePref] = useState<ThemePreference>(() => loadThemePreference(options));
  const [systemScheme, setSystemScheme] = useState<'light' | 'dark'>(() =>
    resolveColorScheme('system'),
  );
  const resolvedTheme: 'light' | 'dark' =
    themePref.mode === 'system' ? systemScheme : themePref.mode;

  const handleChangeTheme = useCallback((next: ThemePreference) => {
    setThemePref(next);
    if (next.mode === 'system') {
      setSystemScheme(resolveColorScheme('system'));
    }
  }, []);

  const toggleTheme = useCallback(() => {
    handleChangeTheme({
      ...themePref,
      mode: resolvedTheme === 'dark' ? 'light' : 'dark',
    });
  }, [handleChangeTheme, resolvedTheme, themePref]);

  useEffect(() => {
    applyThemePreference(themePref, storageKey);
    if (themePref.mode !== 'system' || typeof window.matchMedia !== 'function') {
      return;
    }
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const listener = () => {
      const next = applyThemePreference(themePref, storageKey);
      setSystemScheme(next);
    };
    mq.addEventListener('change', listener);
    return () => mq.removeEventListener('change', listener);
  }, [storageKey, themePref]);

  return {
    themePref,
    resolvedTheme,
    handleChangeTheme,
    toggleTheme,
  };
}
