// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from 'vitest';
import { assistantQueryUrl, variantQuestion } from '../src/lib/assistantUrl';

describe('the assistant opens on the question that arose here', () => {
  it('carries the term to the search page', () => {
    const url = assistantQueryUrl('https://bra.example.org/', 'BRCA1');
    expect(url).toBe('https://bra.example.org/literature?q=BRCA1');
  });

  it('works whether or not the base ends in a slash', () => {
    expect(assistantQueryUrl('https://bra.example.org', 'TP53')).toBe(
      assistantQueryUrl('https://bra.example.org/', 'TP53'),
    );
  });

  it('keeps a path the deployment put in the base', () => {
    expect(assistantQueryUrl('https://demo.example.org/bra/', 'cholera')).toBe(
      'https://demo.example.org/bra/literature?q=cholera',
    );
  });

  it('escapes what a researcher may paste', () => {
    const url = assistantQueryUrl('https://bra.example.org/', 'chr1:55051215 G>A');
    expect(url).toContain('q=chr1%3A55051215+G%3EA');
  });

  it('returns nothing to render rather than a link that goes nowhere', () => {
    expect(assistantQueryUrl('https://bra.example.org/', '   ')).toBe('');
    expect(assistantQueryUrl('', 'BRCA1')).toBe('');
    expect(assistantQueryUrl(null, 'BRCA1')).toBe('');
    expect(assistantQueryUrl('javascript:alert(1)', 'BRCA1')).toBe('');
  });

  it('asks about a variant the way a person would write it', () => {
    expect(variantQuestion('1', 55051215, 'G', 'A')).toBe('chr1:55051215 G>A');
    expect(variantQuestion('X', '123', '', '')).toBe('chrX:123');
  });

  it('asks nothing when there is no position to ask about', () => {
    expect(variantQuestion('', 123, 'G', 'A')).toBe('');
    expect(variantQuestion('1', null, 'G', 'A')).toBe('');
  });
});
