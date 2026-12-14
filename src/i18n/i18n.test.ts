import { describe, expect, it } from 'vitest';
import { en } from './en';
import { zh } from './zh';

describe('i18n localization bundles', () => {
  it('keeps zh and en localization key trees strictly synchronized', () => {
    function collectKeys(obj: Record<string, unknown>, prefix = ''): string[] {
      const keys: string[] = [];
      for (const [k, v] of Object.entries(obj)) {
        const next = prefix ? `${prefix}.${k}` : k;
        if (v && typeof v === 'object' && !Array.isArray(v)) {
          keys.push(...collectKeys(v as Record<string, unknown>, next));
        } else {
          keys.push(next);
        }
      }
      return keys.sort();
    }

    expect(collectKeys(zh)).toEqual(collectKeys(en));
  });
});
