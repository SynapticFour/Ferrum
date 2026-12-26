/**
 * Which of four things a list is doing, so that "we could not ask" is never drawn as
 * "there is nothing".
 *
 * Every list in this interface took `data = []` from its query and rendered the empty
 * state when the array was empty. That reads correctly until the request fails: the
 * default fires, the list is empty, and the page tells the user a fact. The access list
 * said "You have not submitted any access requests" to a researcher who had submitted
 * several and whose gateway was simply unreachable.
 *
 * It is the same mistake as a federated count that omits a silent node, one level up. A
 * number or a list that quietly leaves out what it could not reach is not merely
 * incomplete -- it is a confident statement about the world, and it is wrong.
 */
export type ListState = 'loading' | 'failed' | 'empty' | 'ready';

export function listState(input: {
  pending?: boolean;
  failed?: boolean;
  count: number;
}): ListState {
  // Failure wins over emptiness: a list that could not load has no business claiming to
  // be empty. Loading wins over failure only while nothing has been decided yet.
  if (input.pending) return 'loading';
  if (input.failed) return 'failed';
  return input.count > 0 ? 'ready' : 'empty';
}

/** True when the rows shown may be missing entries the request did not return. */
export function isPartial(state: ListState, count: number): boolean {
  return state === 'failed' && count > 0;
}
