import { useCallback, useEffect, useState } from 'react';
import {
  applyThemePreference,
  loadThemePreference,
  resolveColorScheme,
  type ThemePreference,
} from '../utils/theme';

export function useThemePreference() {
  const [themePref, setThemePref] = useState<ThemePreference>(() => loadThemePreference());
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
    applyThemePreference(themePref);
    if (themePref.mode !== 'system' || typeof window.matchMedia !== 'function') {
      return;
    }
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const listener = () => {
      const next = applyThemePreference(themePref);
      setSystemScheme(next);
    };
    mq.addEventListener('change', listener);
    return () => mq.removeEventListener('change', listener);
  }, [themePref]);

  return {
    themePref,
    resolvedTheme,
    handleChangeTheme,
    toggleTheme,
  };
}
