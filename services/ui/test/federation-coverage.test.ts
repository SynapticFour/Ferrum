// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from 'vitest';
import { federationCoverage, type PathogenAnswer } from '../src/lib/pathogenQuery';

const answer = (over: Partial<PathogenAnswer>): PathogenAnswer => ({
  exists: false,
  count: 0,
  referenceGenome: null,
  local: { exists: false, count: 0 },
  peers: [],
  warnings: [],
  ...over,
});

describe('a federated answer says how much of the network it covers', () => {
  it('counts this node and every peer that replied', () => {
    expect(
      federationCoverage(answer({ peers: [{ peer: 'a', count: 2 }, { peer: 'b', count: 0 }] })),
    ).toEqual({ answered: 3, silent: 0, complete: true });
  });

  it('counts a node that did not answer as silent, not as a zero', () => {
    const coverage = federationCoverage(
      answer({ peers: [{ peer: 'a', count: 2 }, { peer: 'b', error: 'timeout' }] }),
    );
    expect(coverage).toEqual({ answered: 2, silent: 1, complete: false });
  });

  it('is not complete when any node was silent, however many answered', () => {
    const peers = [
      { peer: 'a', count: 1 },
      { peer: 'b', count: 1 },
      { peer: 'c', count: 1 },
      { peer: 'd', error: 'connection refused' },
    ];
    expect(federationCoverage(answer({ peers })).complete).toBe(false);
  });

  it('does not count a local node the response did not carry', () => {
    expect(federationCoverage(answer({ local: null, peers: [{ peer: 'a', count: 1 }] }))).toEqual({
      answered: 1,
      silent: 0,
      complete: true,
    });
  });

  it('treats a single node that answered as complete, because nothing was silent', () => {
    expect(federationCoverage(answer({ peers: [] }))).toEqual({
      answered: 1,
      silent: 0,
      complete: true,
    });
  });

  it('reports no coverage at all when every peer was silent and there is no local answer', () => {
    expect(
      federationCoverage(answer({ local: null, peers: [{ peer: 'a', error: 'timeout' }] })),
    ).toEqual({ answered: 0, silent: 1, complete: false });
  });
});
