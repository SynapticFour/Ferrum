// SPDX-License-Identifier: Apache-2.0
/**
 * The brand tokens are measured here, not asserted in a comment.
 *
 * The earlier copy of this file claimed to be the brand and was not: its accent, used as
 * the focus ring, sat at 2.37:1 on the light theme's white against the 3:1 a focus
 * indicator needs. A note asking the next person to keep it in sync is not a check.
 */
import { existsSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const css = readFileSync(new URL('../src/styles/synapticfour-brand-tokens.css', import.meta.url), 'utf8');

/** The stylesheet with its comments removed, so a selector named in prose is not a rule. */
const rules = css.replace(/\/\*[\s\S]*?\*\//g, '');

/**
 * Read a token out of one rule block.
 *
 * The first version of this split the file on the selector text, which matched the word
 * `.light` inside a comment and then read :root's value -- a helper that quietly reported
 * the wrong number for the exact thing these tests exist to check. It now strips comments
 * and reads only between that selector's own braces.
 */
function token(name: string, selector = ':root'): string {
  const start = rules.indexOf(selector + ' {');
  if (start === -1) throw new Error(`no rule for ${selector}`);
  const open = rules.indexOf('{', start);
  const close = rules.indexOf('}', open);
  const block = rules.slice(open, close);
  const match = block.match(new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})`));
  if (!match) throw new Error(`token --${name} not found in ${selector}`);
  return match[1].toLowerCase();
}

function luminance(hex: string): number {
  const channels = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const linear = channels.map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/**
 * This interface is dark by default: index.css puts --background: 220 18% 8% on :root and
 * the light values under .light. Getting that the wrong way round would put an invisible
 * ring on the theme most people actually see, so each test names its selector.
 */
const DARK_DEFAULT = '#111318';
const LIGHT_OPT_IN = '#ffffff';

describe('the brand tokens are the published brand', () => {
  it('carries paper and ink, not a blue-grey approximation of them', () => {
    expect(token('sf-color-background')).toBe('#f5f6f2');
    expect(token('sf-color-surface')).toBe('#ffffff');
    expect(token('sf-color-navy')).toBe('#0f1b2a');
  });

  it('carries the measured data-path teal, not a sky blue', () => {
    expect(token('sf-color-teal')).toBe('#0b6e6b');
    expect(contrast(token('sf-color-teal'), token('sf-color-background'))).toBeGreaterThanOrEqual(4.5);
    expect(contrast(token('sf-color-teal'), token('sf-color-surface'))).toBeGreaterThanOrEqual(4.5);
  });

  it('names the brand fonts rather than falling back to whatever the system has', () => {
    expect(css).toContain("--sf-font-sans: 'Instrument Sans'");
    expect(css).toContain("--sf-font-mono: 'JetBrains Mono'");
  });
});

describe('a keyboard user can find the focus ring on either theme', () => {
  it('passes the 3:1 a focus indicator needs on the dark default, set on :root', () => {
    expect(contrast(token('sf-focus-ring'), DARK_DEFAULT)).toBeGreaterThanOrEqual(3);
  });

  it('passes it on the light theme, set under .light', () => {
    expect(contrast(token('sf-focus-ring', '.light'), LIGHT_OPT_IN)).toBeGreaterThanOrEqual(3);
  });

  it('would have refused the ring this file used to carry, which failed on light', () => {
    expect(contrast('#0ea5e9', LIGHT_OPT_IN)).toBeLessThan(3);
  });

  it('would refuse a ring that only passed on one of the two themes', () => {
    expect(contrast('#4fc1b8', LIGHT_OPT_IN)).toBeLessThan(3);
    expect(contrast('#0f1b2a', DARK_DEFAULT)).toBeLessThan(3);
  });
});

describe('body text reads on the surfaces it is put on', () => {
  it.each([
    ['sf-color-navy-text', 'sf-color-background'],
    ['sf-color-navy-text', 'sf-color-surface'],
    ['sf-color-stone', 'sf-color-background'],
    ['sf-color-stone', 'sf-color-surface'],
    ['sf-color-live', 'sf-color-live-bg'],
    ['sf-color-planned', 'sf-color-planned-bg'],
    ['sf-color-evidence', 'sf-color-evidence-bg'],
  ])('%s on %s', (fg, bg) => {
    expect(contrast(token(fg), token(bg))).toBeGreaterThanOrEqual(4.5);
  });

  it('keeps the on-ink pairs legible on ink', () => {
    expect(contrast(token('sf-color-on-navy'), token('sf-color-navy'))).toBeGreaterThanOrEqual(4.5);
    expect(contrast(token('sf-color-on-navy-muted'), token('sf-color-navy'))).toBeGreaterThanOrEqual(4.5);
    expect(contrast(token('sf-color-teal-light'), token('sf-color-navy'))).toBeGreaterThanOrEqual(4.5);
  });
});

describe('the brand fonts are served by the product, not fetched from a font host', () => {
  it('declares a face for every weight the interface uses', () => {
    for (const file of [
      'instrument-sans-latin-400-normal.woff2',
      'instrument-sans-latin-600-normal.woff2',
      'instrument-sans-latin-ext-400-normal.woff2',
      'instrument-sans-latin-ext-600-normal.woff2',
      'jetbrains-mono-latin-400-normal.woff2',
    ]) {
      expect(css).toContain(`/fonts/${file}`);
      expect(existsSync(new URL(`../public/fonts/${file}`, import.meta.url))).toBe(true);
    }
  });

  it('ships the licence beside the files it is the licence for', () => {
    expect(existsSync(new URL('../public/fonts/instrument-sans-ofl.txt', import.meta.url))).toBe(true);
    expect(existsSync(new URL('../public/fonts/jetbrains-mono-ofl.txt', import.meta.url))).toBe(true);
  });

  it('asks no font host for anything', () => {
    expect(css).not.toContain('fonts.googleapis');
    expect(css).not.toContain('fonts.gstatic');
  });

  it('keeps a system fallback, because these faces carry no Arabic', () => {
    expect(css).toMatch(/--sf-font-sans:[^;]*system-ui/);
  });
});
