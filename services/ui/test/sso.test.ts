import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  buildBrokerLoginUrl,
  buildBrokerLogoutUrl,
  markSilentSignInTried,
  parseAuthError,
  rememberReturnTo,
  silentSignInTried,
  takeReturnTo,
} from '@/lib/auth';

function memoryStorage(): Storage {
  const data = new Map<string, string>();
  return {
    get length() {
      return data.size;
    },
    clear: () => data.clear(),
    getItem: (k) => (data.has(k) ? (data.get(k) as string) : null),
    key: (i) => Array.from(data.keys())[i] ?? null,
    removeItem: (k) => void data.delete(k),
    setItem: (k, v) => void data.set(k, String(v)),
  };
}

beforeEach(() => {
  vi.stubGlobal('window', { location: { origin: 'https://ui.example.org' } });
  vi.stubGlobal('sessionStorage', memoryStorage());
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('single sign-on helpers', () => {
  it('adds prompt=none for silent sign-in', () => {
    const url = buildBrokerLoginUrl('https://broker.example.org/login', 'none');
    expect(url).toBe(
      'https://broker.example.org/login?return_url=https%3A%2F%2Fui.example.org%2Fauth%2Fcallback&prompt=none',
    );
    expect(buildBrokerLoginUrl('https://broker.example.org/login')).not.toContain('prompt=');
  });

  it('derives the broker logout URL from the login URL', () => {
    expect(buildBrokerLogoutUrl('https://broker.example.org/login?idp=kc')).toBe(
      'https://broker.example.org/logout?return_url=https%3A%2F%2Fui.example.org%2F',
    );
    expect(buildBrokerLogoutUrl('https://broker.example.org/authorize')).toBeNull();
  });

  it('reads login_required from query or fragment', () => {
    expect(parseAuthError('?error=login_required&state=x', '')).toBe('login_required');
    expect(parseAuthError('', '#error=login_required')).toBe('login_required');
    expect(parseAuthError('', '#access_token=abc')).toBeNull();
  });

  it('tries silent sign-in once per tab', () => {
    expect(silentSignInTried()).toBe(false);
    markSilentSignInTried();
    expect(silentSignInTried()).toBe(true);
  });

  it('returns only same-app paths after sign-in', () => {
    rememberReturnTo('/workspaces');
    expect(takeReturnTo()).toBe('/workspaces');
    expect(takeReturnTo()).toBe('/');
    rememberReturnTo('//evil.example');
    expect(takeReturnTo()).toBe('/');
  });
});
