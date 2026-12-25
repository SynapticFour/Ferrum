// SPDX-License-Identifier: Apache-2.0

/**
 * What a run is doing, in words.
 *
 * A study of twelve early-career genomics researchers found the same complaint over and
 * over: the tools are a black box. One described submitting a job, not knowing whether it
 * worked, and learning of the failure hours later. Nine of twelve asked for clearer error
 * messages before anything else.
 *
 * This page showed `EXECUTOR_ERROR` in a badge and, on the problem panel, the sentence
 * "WES run EXECUTOR_ERROR". Both are true and neither says what happened. The states
 * below are the WES specification's; what is new is that each one also says what it means
 * for the person waiting, and what they can do next.
 */

export type RunState =
  | 'UNKNOWN'
  | 'QUEUED'
  | 'INITIALIZING'
  | 'RUNNING'
  | 'PAUSED'
  | 'COMPLETE'
  | 'EXECUTOR_ERROR'
  | 'SYSTEM_ERROR'
  | 'CANCELED'
  | 'CANCELING'
  | 'PREEMPTED';

export type RunTone = 'waiting' | 'working' | 'done' | 'failed' | 'stopped';

export interface RunNarrative {
  /** Message key for the one-line explanation. */
  readonly key: string;
  /** How the line should read: colour and urgency follow from this, not from the state. */
  readonly tone: RunTone;
  /** Message key for what the person can do now, when there is something. */
  readonly nextKey?: string;
  /** True when the failure is the workflow's own, not the platform's. */
  readonly blameWorkflow?: boolean;
}

const NARRATIVES: Record<RunState, RunNarrative> = {
  UNKNOWN: { key: 'run.story.unknown', tone: 'waiting' },
  QUEUED: { key: 'run.story.queued', tone: 'waiting', nextKey: 'run.story.queuedNext' },
  INITIALIZING: { key: 'run.story.initializing', tone: 'working' },
  RUNNING: { key: 'run.story.running', tone: 'working' },
  PAUSED: { key: 'run.story.paused', tone: 'stopped' },
  COMPLETE: { key: 'run.story.complete', tone: 'done', nextKey: 'run.story.completeNext' },
  EXECUTOR_ERROR: {
    key: 'run.story.executorError',
    tone: 'failed',
    nextKey: 'run.story.executorErrorNext',
    blameWorkflow: true,
  },
  SYSTEM_ERROR: {
    key: 'run.story.systemError',
    tone: 'failed',
    nextKey: 'run.story.systemErrorNext',
  },
  CANCELED: { key: 'run.story.canceled', tone: 'stopped', nextKey: 'run.story.canceledNext' },
  CANCELING: { key: 'run.story.canceling', tone: 'stopped' },
  PREEMPTED: { key: 'run.story.preempted', tone: 'stopped', nextKey: 'run.story.preemptedNext' },
};

/** The narrative for a state, including one this build does not know. */
export function runNarrative(state: string | undefined | null): RunNarrative {
  if (!state) return NARRATIVES.UNKNOWN;
  const known = NARRATIVES[state.toUpperCase() as RunState];
  return known ?? NARRATIVES.UNKNOWN;
}

/** Whether the run has stopped for good, whatever the outcome. */
export function hasFinished(state: string | undefined | null): boolean {
  const tone = runNarrative(state).tone;
  return tone === 'done' || tone === 'failed' || tone === 'stopped';
}

/** How long the run has been in this state, for the line that says "running for…". */
export function minutesSince(iso: string | undefined | null, now: Date = new Date()): number | null {
  if (!iso) return null;
  const started = Date.parse(iso);
  if (Number.isNaN(started)) return null;
  const minutes = Math.floor((now.getTime() - started) / 60000);
  return minutes >= 0 ? minutes : null;
}
