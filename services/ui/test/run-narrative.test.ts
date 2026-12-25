// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from 'vitest';
import { hasFinished, minutesSince, runNarrative } from '../src/lib/runNarrative';
import { en } from '../src/i18n/en';

describe('a run says what it is doing', () => {
  it('gives every WES state a line of its own', () => {
    const states = [
      'QUEUED', 'INITIALIZING', 'RUNNING', 'PAUSED', 'COMPLETE',
      'EXECUTOR_ERROR', 'SYSTEM_ERROR', 'CANCELED', 'CANCELING', 'PREEMPTED',
    ];
    const keys = states.map((state) => runNarrative(state).key);
    expect(new Set(keys).size).toBe(states.length);
    expect(keys).not.toContain('run.story.unknown');
  });

  it('falls back instead of showing a blank line for a state it does not know', () => {
    expect(runNarrative('WARP_DRIVE').key).toBe('run.story.unknown');
    expect(runNarrative(undefined).key).toBe('run.story.unknown');
    expect(runNarrative('').key).toBe('run.story.unknown');
  });

  it('reads a state whatever its case', () => {
    expect(runNarrative('running').key).toBe(runNarrative('RUNNING').key);
  });

  it('separates the workflow failing from the platform failing', () => {
    expect(runNarrative('EXECUTOR_ERROR').blameWorkflow).toBe(true);
    expect(runNarrative('SYSTEM_ERROR').blameWorkflow).toBeUndefined();
  });

  it('offers a next step wherever there is one to offer', () => {
    for (const state of ['QUEUED', 'COMPLETE', 'EXECUTOR_ERROR', 'SYSTEM_ERROR', 'CANCELED']) {
      expect(runNarrative(state).nextKey, state).toBeTruthy();
    }
  });

  it('knows which runs have stopped', () => {
    expect(hasFinished('RUNNING')).toBe(false);
    expect(hasFinished('QUEUED')).toBe(false);
    expect(hasFinished('COMPLETE')).toBe(true);
    expect(hasFinished('EXECUTOR_ERROR')).toBe(true);
    expect(hasFinished('CANCELED')).toBe(true);
  });

  it('counts the minutes a run has been going, and refuses nonsense', () => {
    const now = new Date('2026-12-25T12:00:00Z');
    expect(minutesSince('2026-12-25T11:56:00Z', now)).toBe(4);
    expect(minutesSince('2026-12-25T12:30:00Z', now)).toBeNull();
    expect(minutesSince('not a date', now)).toBeNull();
    expect(minutesSince(undefined, now)).toBeNull();
  });

  it('has English for every key it names', () => {
    const story = (en as any).run.story as Record<string, string>;
    const states = [
      'UNKNOWN', 'QUEUED', 'INITIALIZING', 'RUNNING', 'PAUSED', 'COMPLETE',
      'EXECUTOR_ERROR', 'SYSTEM_ERROR', 'CANCELED', 'CANCELING', 'PREEMPTED',
    ];
    for (const state of states) {
      const narrative = runNarrative(state);
      for (const key of [narrative.key, narrative.nextKey].filter(Boolean) as string[]) {
        const leaf = key.replace('run.story.', '');
        expect(story[leaf], key).toBeTruthy();
      }
    }
  });
});
