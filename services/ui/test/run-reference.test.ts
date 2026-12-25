// SPDX-License-Identifier: Apache-2.0
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { isSettled, runReference, runReferenceUrl } from '../src/lib/runReference';

const full = {
  runId: 'run-7f3a',
  workflowName: 'variant-calling',
  workflowUrl: 'https://trs.example.org/tools/5/versions/1.2.0',
  state: 'COMPLETE',
  startedAt: '2026-12-01T09:14:00Z',
  endedAt: '2026-12-01T10:02:00Z',
  exitCode: 0,
  origin: 'https://ui.example.org/',
};

describe('the reference says which run produced a result', () => {
  it('carries every field the interface knows, in a fixed order', () => {
    expect(runReference(full).split('\n')).toEqual([
      'run: run-7f3a',
      'workflow: variant-calling',
      'workflow-source: https://trs.example.org/tools/5/versions/1.2.0',
      'state: COMPLETE',
      'started: 2026-12-01T09:14:00Z',
      'ended: 2026-12-01T10:02:00Z',
      'exit-code: 0',
      'link: https://ui.example.org/workflows/runs/run-7f3a',
    ]);
  });

  it('leaves out what it does not know rather than guessing it', () => {
    const text = runReference({ runId: 'run-7f3a', state: 'COMPLETE' });
    expect(text).toBe('run: run-7f3a\nstate: COMPLETE');
    expect(text).not.toContain('workflow');
    expect(text).not.toContain('undefined');
    expect(text).not.toContain('link');
  });

  it('keeps exit code zero, which is a result and not a missing value', () => {
    expect(runReference({ runId: 'r', exitCode: 0 })).toContain('exit-code: 0');
    expect(runReference({ runId: 'r', exitCode: null })).not.toContain('exit-code');
  });

  it('says so when the run had not finished', () => {
    expect(runReference({ runId: 'r', state: 'RUNNING' })).toContain('still running');
    expect(runReference({ runId: 'r', state: 'COMPLETE' })).not.toContain('still running');
    expect(runReference({ runId: 'r', state: 'EXECUTOR_ERROR' })).not.toContain('still running');
  });

  it('knows which states have stopped for good', () => {
    for (const state of ['COMPLETE', 'EXECUTOR_ERROR', 'SYSTEM_ERROR', 'CANCELED']) {
      expect(isSettled(state)).toBe(true);
    }
    for (const state of ['QUEUED', 'INITIALIZING', 'RUNNING', 'PAUSED', 'CANCELING', '', null]) {
      expect(isSettled(state)).toBe(false);
    }
  });

  it('builds a link that resolves, from wherever the interface is served', () => {
    expect(runReferenceUrl('run-7f3a', 'https://ui.example.org')).toBe(
      'https://ui.example.org/workflows/runs/run-7f3a',
    );
    expect(runReferenceUrl('run-7f3a', 'https://example.org/ferrum/')).toBe(
      'https://example.org/ferrum/workflows/runs/run-7f3a',
    );
    expect(runReferenceUrl('a b/c', 'https://ui.example.org')).toBe(
      'https://ui.example.org/workflows/runs/a%20b%2Fc',
    );
    expect(runReferenceUrl('run-7f3a', 'https://ui.example.org/runs/other?tab=log#x')).toBe(
      'https://ui.example.org/runs/other/workflows/runs/run-7f3a',
    );
  });

  it('refuses a link it cannot build rather than returning a broken one', () => {
    expect(runReferenceUrl('', 'https://ui.example.org')).toBe('');
    expect(runReferenceUrl('run-7f3a', '')).toBe('');
    expect(runReferenceUrl('run-7f3a', 'javascript:alert(1)')).toBe('');
    expect(runReferenceUrl('run-7f3a', 'not a url')).toBe('');
  });

  it('has nothing to say without a run', () => {
    expect(runReference({ runId: '   ' })).toBe('');
  });
});

describe('the link in a reference is a route this interface actually has', () => {
  it('matches the path the router registers, read from the router itself', () => {
    const router = readFileSync(new URL('../src/router.tsx', import.meta.url), 'utf8');
    const match = router.match(/path:\s*'(\/[^']*runs\/\$runId)'/);
    expect(match, 'the run detail route was not found in router.tsx').toBeTruthy();
    const route = match![1].replace('$runId', '');
    expect(runReferenceUrl('abc', 'https://ui.example.org')).toBe(
      `https://ui.example.org${route}abc`,
    );
  });
});
