// SPDX-License-Identifier: Apache-2.0
/**
 * The interface's own palette, measured rather than assumed.
 *
 * The brand-token file was corrected earlier, but it only fed the focus ring and the
 * fonts: the interface's actual colours live here, and they were still a sky blue. So the
 * product looked nothing like the admin interface beside it -- and white on that blue read
 * 2.86:1 on the primary button, the most prominent action in the product.
 *
 * Found by building the page and looking at it. No test caught it, because no test
 * measured what the interface actually renders.
 */
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const css = readFileSync(new URL('../src/index.css', import.meta.url), 'utf8');

/** `H S% L%` as the stylesheet writes it, to an `#rrggbb`. */
function hslToHex(value: string): string {
  const [h, s, l] = value.trim().split(/\s+/).map((part) => parseFloat(part));
  const a = (s / 100) * Math.min(l / 100, 1 - l / 100);
  const channel = (n: number) => {
    const k = (n + h / 30) % 12;
    const v = l / 100 - a * Math.max(-1, Math.min(k - 3, Math.min(9 - k, 1)));
    return Math.round(255 * v)
      .toString(16)
      .padStart(2, '0');
  };
  return `#${channel(0)}${channel(8)}${channel(4)}`;
}

function token(name: string, selector: string): string {
  const start = css.indexOf(selector);
  expect(start, `${selector} block not found`).toBeGreaterThan(-1);
  const block = css.slice(start, css.indexOf('}', start));
  const match = block.match(new RegExp(`--${name}:\\s*([^;/]+)[;/]`));
  expect(match, `--${name} not found under ${selector}`).toBeTruthy();
  return hslToHex(match![1]);
}

function luminance(hex: string): number {
  const parts = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const linear = parts.map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const DARK = ':root {';
const LIGHT = '.light {';

describe('the primary action can be read', () => {
  it.each([
    ['the dark default', DARK],
    ['the light theme', LIGHT],
  ])('on %s', (_label, selector) => {
    const ratio = contrast(token('primary-foreground', selector), token('primary', selector));
    expect(ratio).toBeGreaterThanOrEqual(4.5);
  });

  it('would have refused the sky blue this replaced', () => {
    expect(contrast('#ffffff', hslToHex('199 89% 48%'))).toBeLessThan(4.5);
    expect(contrast('#ffffff', hslToHex('199 89% 42%'))).toBeLessThan(4.5);
  });
});

/**
 * Within one step per channel of the design system's value.
 *
 * This stylesheet writes colours as `H S% L%` with whole-number percentages, which cannot
 * land on every hex exactly: the console teal #4fc1b8 comes back as #4ec1b7. That is the
 * notation, not a different colour, so the check allows a single step and no more -- wide
 * enough for the rounding, far too narrow for a blue.
 */
function isNear(actual: string, wanted: string): boolean {
  return [1, 3, 5].every(
    (i) => Math.abs(parseInt(actual.slice(i, i + 2), 16) - parseInt(wanted.slice(i, i + 2), 16)) <= 1,
  );
}

describe('the interface wears the brand accent', () => {
  it('uses the design system teal, not a blue of its own', () => {
    for (const [name, selector, wanted] of [
      ['primary', DARK, '#4fc1b8'],
      ['primary', LIGHT, '#0b6e6b'],
      ['ring', DARK, '#4fc1b8'],
      ['ring', LIGHT, '#0b6e6b'],
    ] as const) {
      const actual = token(name, selector);
      expect(isNear(actual, wanted), `--${name} is ${actual}, not the brand's ${wanted}`).toBe(true);
    }
  });

  it('would refuse a colour that is merely close-ish', () => {
    expect(isNear('#4fc1b8', '#0ea5e9')).toBe(false);
    expect(isNear('#4fc1b8', '#4fc1bb')).toBe(false);
  });

  it('has no sky blue left anywhere in the theme', () => {
    expect(css).not.toContain('199 89%');
  });
});

describe('body text reads on the page and on a card', () => {
  it.each([
    ['the dark default', DARK],
    ['the light theme', LIGHT],
  ])('on %s', (_label, selector) => {
    for (const ground of ['background', 'card'] as const) {
      expect(contrast(token('foreground', selector), token(ground, selector))).toBeGreaterThanOrEqual(4.5);
    }
    expect(contrast(token('muted-foreground', selector), token('background', selector))).toBeGreaterThanOrEqual(4.5);
  });
});
