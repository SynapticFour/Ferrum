// SPDX-License-Identifier: Apache-2.0
/**
 * What a colleague needs in order to know which run produced a result.
 *
 * Researchers in a user-centred study described the same difficulty: passing a result to
 * a colleague or into another pipeline, with no settled way to say *which* run it came
 * from. What gets pasted into a message is usually a run id and nothing else, and a bare
 * id does not say what was run, on which version, or whether it had even finished.
 *
 * This builds the reference instead: every field the interface already knows, and not one
 * it does not. An unknown field is left out rather than filled with a plausible value --
 * a reference whose workflow version is a guess is worse than one that admits the gap.
 */

export interface RunReferenceInput {
  runId: string;
  workflowName?: string | null;
  workflowUrl?: string | null;
  state?: string | null;
  startedAt?: string | null;
  endedAt?: string | null;
  exitCode?: number | null;
  /** Where this interface is served, so the reference carries a link that resolves. */
  origin?: string | null;
}

const FINISHED = new Set(['COMPLETE', 'EXECUTOR_ERROR', 'SYSTEM_ERROR', 'CANCELED']);

/** True when the run has stopped for good. A reference to a running job says so. */
export function isSettled(state?: string | null): boolean {
  return FINISHED.has((state ?? '').trim().toUpperCase());
}

/** The run's own page, when we know where this interface is served. */
export function runReferenceUrl(runId: string, origin?: string | null): string {
  const id = runId.trim();
  const root = (origin ?? '').trim();
  if (!id || !root) return '';
  try {
    const url = new URL(root);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return '';
    url.hash = '';
    url.search = '';
    // The route is /workflows/runs/$runId (src/router.tsx). The first version of this built
  // /runs/<id>, which is not a route here: every reference anyone copied carried a link
  // that resolved to "Not Found". Found by opening the built page, not by a test -- the
  // tests agreed with the code because both had the path wrong.
  url.pathname = url.pathname.replace(/\/+$/, '') + '/workflows/runs/' + encodeURIComponent(id);
    return url.toString();
  } catch {
    return '';
  }
}

/**
 * The reference as plain text, one field a line, in a fixed order so that two people
 * comparing two references are comparing the same lines.
 */
export function runReference(input: RunReferenceInput): string {
  const id = input.runId.trim();
  if (!id) return '';
  const lines: string[] = [`run: ${id}`];
  const workflow = (input.workflowName ?? '').trim();
  if (workflow) lines.push(`workflow: ${workflow}`);
  const url = (input.workflowUrl ?? '').trim();
  if (url) lines.push(`workflow-source: ${url}`);
  const state = (input.state ?? '').trim().toUpperCase();
  if (state) {
    lines.push(`state: ${state}${isSettled(state) ? '' : ' (still running when this was written)'}`);
  }
  const started = (input.startedAt ?? '').trim();
  if (started) lines.push(`started: ${started}`);
  const ended = (input.endedAt ?? '').trim();
  if (ended) lines.push(`ended: ${ended}`);
  if (typeof input.exitCode === 'number') lines.push(`exit-code: ${input.exitCode}`);
  const link = runReferenceUrl(id, input.origin);
  if (link) lines.push(`link: ${link}`);
  return lines.join('\n');
}
