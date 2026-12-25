// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from 'vitest';
import { GLOSSARY, glossaryUrl, resolveDocsUrl } from '../src/lib/glossary';

const BASE = 'https://explained.example.org';

describe('a term in the product resolves to the page that explains it', () => {
  it('builds the page address in the reader’s language', () => {
    expect(glossaryUrl(BASE, 'beacon', 'de')).toBe('https://explained.example.org/de/beacon/');
    expect(glossaryUrl(BASE, 'drs', 'fr')).toBe('https://explained.example.org/fr/drs/');
  });

  it('reads in English where the pages are not written in the reader’s language', () => {
    expect(glossaryUrl(BASE, 'runs', 'ar')).toBe('https://explained.example.org/en/runs/');
    expect(glossaryUrl(BASE, 'runs', '')).toBe('https://explained.example.org/en/runs/');
  });

  it('keeps a path the deployment chose, and drops a query or fragment', () => {
    expect(glossaryUrl('https://example.org/docs/', 'audit', 'en')).toBe(
      'https://example.org/docs/en/audit/',
    );
    expect(glossaryUrl('https://example.org/docs?x=1#y', 'audit', 'en')).toBe(
      'https://example.org/docs/en/audit/',
    );
  });

  it('renders no link rather than a broken one', () => {
    expect(glossaryUrl('', 'beacon', 'en')).toBe('');
    expect(glossaryUrl(null, 'beacon', 'en')).toBe('');
    expect(glossaryUrl('javascript:alert(1)', 'beacon', 'en')).toBe('');
    expect(glossaryUrl('not a url', 'beacon', 'en')).toBe('');
  });

  it('points a customer’s installation nowhere until someone configures it', () => {
    expect(resolveDocsUrl(undefined, undefined)).toBe('');
    expect(resolveDocsUrl(null, '')).toBe('');
    expect(resolveDocsUrl('https://a.example.org', 'https://b.example.org')).toBe(
      'https://a.example.org/',
    );
    expect(resolveDocsUrl('', 'https://b.example.org')).toBe('https://b.example.org/');
  });

  it('lists only subjects that have a page, with a usable slug each', () => {
    for (const [subject, slug] of Object.entries(GLOSSARY)) {
      expect(slug, `${subject} has an empty slug`).toMatch(/^[a-z][a-z-]*$/);
    }
    expect(Object.keys(GLOSSARY).length).toBeGreaterThan(0);
  });
});
