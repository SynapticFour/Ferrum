// SPDX-License-Identifier: Apache-2.0
/**
 * What makes an access request answerable.
 *
 * The access decision service requires a justification of at least this many characters
 * (MIN_JUSTIFICATION_CHARS in crates/access-decision-service). This interface used to send
 * the field as undefined when empty and let the submit button through on a project alone,
 * so a researcher could fill the form in, press submit, and be handed a 400 by the server.
 * The rule belongs where the person is typing, not behind the request.
 *
 * The number is small on purpose: of 35 data access committee members surveyed, 71% named
 * an incomplete application form as their biggest bottleneck. A sentence is not a hurdle;
 * a blank field is weeks of waiting for someone to ask what the project is for.
 */
export const MIN_JUSTIFICATION_CHARS = 40;

/** How many characters are still needed. Zero once the request can be submitted. */
export function justificationShortfall(text: string): number {
  return Math.max(0, MIN_JUSTIFICATION_CHARS - text.trim().length);
}

/** True when the service will accept this justification. */
export function justificationIsEnough(text: string): boolean {
  return justificationShortfall(text) === 0;
}
