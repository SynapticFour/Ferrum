// SPDX-License-Identifier: Apache-2.0
/**
 * The run list is where a failure is read first, and often only.
 *
 * The badge collapses both failures into one red, so the list said nothing about the
 * difference the person most needs: whether their workflow stopped or the platform did.
 */
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { runNarrative } from '../src/lib/runNarrative';

const page = readFileSync(new URL('../src/pages/WorkflowCenter.tsx', import.meta.url), 'utf8');

describe('the run list says whose failure it was', () => {
  it('tells the two failures apart, which the badge does not', () => {
    const executor = runNarrative('EXECUTOR_ERROR');
    const system = runNarrative('SYSTEM_ERROR');
    expect(executor.tone).toBe('failed');
    expect(system.tone).toBe('failed');
    expect(executor.key).not.toBe(system.key);
    expect(executor.blameWorkflow).toBe(true);
    expect(system.blameWorkflow).not.toBe(true);
  });

  it('shows the line only for a run that ended badly', () => {
    for (const state of ['QUEUED', 'INITIALIZING', 'RUNNING', 'COMPLETE', 'CANCELED'] as const) {
      expect(runNarrative(state).tone).not.toBe('failed');
    }
  });

  it('renders the line from the narrative, not from a second wording of its own', () => {
    expect(page).toContain("runNarrative(r.state).tone === 'failed'");
    expect(page).toContain('t(runNarrative(r.state).key)');
  });

  it('every failed state has a sentence to show', () => {
    for (const state of ['EXECUTOR_ERROR', 'SYSTEM_ERROR'] as const) {
      expect(runNarrative(state).key).toMatch(/^run\.story\./);
    }
  });
});
