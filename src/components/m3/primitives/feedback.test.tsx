// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render } from '@testing-library/react';
import type { M3LoadingIndicatorProps } from '@alerix/m3-loading-indicator/react';

const capturedProps: M3LoadingIndicatorProps[] = [];

vi.mock('@alerix/m3-loading-indicator/react', () => ({
  M3LoadingIndicator: (props: M3LoadingIndicatorProps) => {
    capturedProps.push(props);
    return <canvas data-testid="m3-loading-canvas" />;
  },
}));

import { LoadingIndicator } from './feedback';

afterEach(() => {
  cleanup();
  capturedProps.length = 0;
  document.documentElement.removeAttribute('data-theme');
  document.documentElement.removeAttribute('data-seed');
  document.documentElement.style.removeProperty('--md-sys-color-primary');
  document.documentElement.style.removeProperty('--md-sys-color-on-primary-container');
});

describe('LoadingIndicator', () => {
  it('resolves theme token colors and matches pre-refactor shape ratios', () => {
    document.documentElement.style.setProperty('--md-sys-color-primary', '#8fd5b2');
    document.documentElement.style.setProperty('--md-sys-color-on-primary-container', '#aaf2cd');

    const { rerender } = render(<LoadingIndicator size="sm" label="Loading" />);
    expect(capturedProps.at(-1)).toMatchObject({
      size: 18,
      sizeRatio: 0.79,
      color: '#8fd5b2',
    });

    rerender(<LoadingIndicator size="lg" contained label="Loading" />);
    expect(capturedProps.at(-1)).toMatchObject({
      size: 48,
      sizeRatio: 0.6,
      color: '#aaf2cd',
    });
  });

  it('updates canvas color immediately when root theme attributes change', async () => {
    document.documentElement.style.setProperty('--md-sys-color-primary', '#246a4d');
    render(<LoadingIndicator size="md" label="Loading" />);
    expect(capturedProps.at(-1)?.color).toBe('#246a4d');

    await act(async () => {
      document.documentElement.style.setProperty('--md-sys-color-primary', '#95ccff');
      document.documentElement.dataset.theme = 'dark';
      document.documentElement.dataset.seed = 'ocean';
      await Promise.resolve();
    });

    expect(capturedProps.at(-1)?.color).toBe('#95ccff');
  });
});
