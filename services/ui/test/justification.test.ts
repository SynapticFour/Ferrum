// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from 'vitest';
import {
  MIN_JUSTIFICATION_CHARS,
  justificationIsEnough,
  justificationShortfall,
} from '../src/lib/justification';

describe('the form asks for what the service requires', () => {
  it('mirrors the minimum the access decision service enforces', () => {
    expect(MIN_JUSTIFICATION_CHARS).toBe(40);
  });

  it('counts what is still needed, and stops at zero', () => {
    expect(justificationShortfall('')).toBe(40);
    expect(justificationShortfall('Replicating a published analysis.')).toBe(7);
    expect(
      justificationShortfall('Replicating the published cohort analysis on this dataset.'),
    ).toBe(0);
  });

  it('does not count whitespace as an answer', () => {
    expect(justificationShortfall('   \n\t  ')).toBe(40);
    expect(justificationIsEnough(' '.repeat(80))).toBe(false);
  });

  it('counts a justification padded with spaces by its trimmed length', () => {
    const forty = 'x'.repeat(40);
    expect(justificationIsEnough(`   ${forty}   `)).toBe(true);
    expect(justificationIsEnough(`   ${'x'.repeat(39)}   `)).toBe(false);
  });

  it('accepts exactly the minimum, which the service also accepts', () => {
    expect(justificationIsEnough('x'.repeat(MIN_JUSTIFICATION_CHARS))).toBe(true);
    expect(justificationIsEnough('x'.repeat(MIN_JUSTIFICATION_CHARS - 1))).toBe(false);
  });
});
