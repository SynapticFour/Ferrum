import { describe, expect, it } from 'vitest';
import { isPartial, listState } from '@/lib/listState';

describe('listState', () => {
  it('is loading while the request is still out', () => {
    expect(listState({ pending: true, count: 0 })).toBe('loading');
    expect(listState({ pending: true, failed: true, count: 0 })).toBe('loading');
  });

  it('says failed rather than empty when the request did not come back', () => {
    // The defect this exists for: data defaults to [], so a failure looked like an
    // answer of "none", and the page said so in a complete sentence.
    expect(listState({ failed: true, count: 0 })).toBe('failed');
  });

  it('says failed even when some rows arrived', () => {
    expect(listState({ failed: true, count: 3 })).toBe('failed');
    expect(isPartial(listState({ failed: true, count: 3 }), 3)).toBe(true);
  });

  it('is empty only when the request succeeded and returned nothing', () => {
    expect(listState({ count: 0 })).toBe('empty');
    expect(isPartial(listState({ count: 0 }), 0)).toBe(false);
  });

  it('is ready when rows arrived', () => {
    expect(listState({ count: 1 })).toBe('ready');
  });
});
