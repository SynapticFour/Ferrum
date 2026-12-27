// SPDX-License-Identifier: Apache-2.0
//
// A GA4GH Passport is a bearer credential for controlled-access genomic data. It used
// to be written to sessionStorage *and* localStorage, unconditionally, with no way to
// ask for less -- so it outlived the browser being closed, was there the next morning
// for whoever opened the laptop, and was readable by anything that could run script on
// the origin. Nothing expired it but a sign-out the reader might never perform. The UI
// README, meanwhile, said it was "kept in memory only".
//
// These hold the three things that matter now: it is kept for the tab, a sign-out
// leaves nothing behind, and a reader who was signed in under the old build is carried
// over once rather than stranded holding a token the app can no longer see.

import { beforeEach, describe, expect, it } from 'vitest';
import { loadStoredPassport, storePassport } from '../src/lib/auth';

const KEY = 'ferrum.passport';

/** The smallest thing that behaves like Storage, since the test env has no DOM. */
function makeStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (k: string) => map.get(k) ?? null,
    key: (i: number) => Array.from(map.keys())[i] ?? null,
    removeItem: (k: string) => void map.delete(k),
    setItem: (k: string, v: string) => void map.set(k, v),
  } as Storage;
}

declare const globalThis: Record<string, unknown>;

beforeEach(() => {
  globalThis.sessionStorage = makeStorage();
  globalThis.localStorage = makeStorage();
});

describe('the Passport lives for the tab', () => {
  it('is kept where the tab keeps it, and nowhere that outlives the tab', () => {
    storePassport('jwt-1');
    expect(sessionStorage.getItem(KEY)).toBe('jwt-1');
    expect(localStorage.getItem(KEY)).toBeNull();
    expect(loadStoredPassport()).toBe('jwt-1');
  });

  it('a sign-out leaves nothing behind, including what an older build wrote', () => {
    // As an older build left it: in both.
    sessionStorage.setItem(KEY, 'jwt-old');
    localStorage.setItem(KEY, 'jwt-old');

    storePassport(null);

    expect(sessionStorage.getItem(KEY)).toBeNull();
    expect(localStorage.getItem(KEY)).toBeNull();
    expect(loadStoredPassport()).toBeNull();
  });

  it('carries a reader over from the old build once, then stops keeping it there', () => {
    // Signed in under the old build, then this build loads: the token is only in the
    // place this build no longer writes.
    localStorage.setItem(KEY, 'jwt-carried');

    expect(loadStoredPassport()).toBe('jwt-carried');
    // Moved, not copied: it must not be left in the place that outlives the browser.
    expect(localStorage.getItem(KEY)).toBeNull();
    expect(sessionStorage.getItem(KEY)).toBe('jwt-carried');
  });

  it('prefers the tab\'s own token over a stale one from the old build', () => {
    sessionStorage.setItem(KEY, 'jwt-current');
    localStorage.setItem(KEY, 'jwt-stale');

    expect(loadStoredPassport()).toBe('jwt-current');
  });

  it('says nothing is stored when nothing is, rather than throwing', () => {
    expect(loadStoredPassport()).toBeNull();
  });
});
