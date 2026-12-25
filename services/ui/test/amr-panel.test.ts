// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from 'vitest';
import {
  MAX_GENES,
  genesLeftOut,
  orderPanel,
  panelIsComplete,
  panelQueries,
  parseGeneList,
  type PanelRow,
} from '../src/lib/amrPanel';
import { emptyPathogenForm } from '../src/lib/pathogenQuery';

const row = (over: Partial<PanelRow> & { gene: string }): PanelRow => ({
  count: 0,
  silent: 0,
  complete: true,
  ...over,
});

describe('a person can ask about the genes they are watching', () => {
  it('takes a list however they separate it', () => {
    expect(parseGeneList('blaNDM-1, blaKPC-2; mcr-1\nvanA')).toEqual([
      'blaNDM-1',
      'blaKPC-2',
      'mcr-1',
      'vanA',
    ]);
  });

  it('asks about each gene once, whatever case they typed', () => {
    expect(parseGeneList('blaNDM-1, BLANDM-1, blandm-1')).toEqual(['blaNDM-1']);
  });

  it('ignores empty entries rather than querying for nothing', () => {
    expect(parseGeneList(' , ,,\n  ')).toEqual([]);
    expect(parseGeneList('mcr-1,,vanA')).toEqual(['mcr-1', 'vanA']);
  });

  it('holds everything else about the search the same across the panel', () => {
    const form = { ...emptyPathogenForm, organism: 'NCBITaxon:666', country: 'KE' };
    const queries = panelQueries(form, 'blaNDM-1, mcr-1');
    expect(queries).toHaveLength(2);
    expect(queries.map((q) => q.amrGene)).toEqual(['blaNDM-1', 'mcr-1']);
    for (const q of queries) {
      expect(q.organism).toBe('NCBITaxon:666');
      expect(q.country).toBe('KE');
    }
  });

  it('stops at a limit and says how many it left out', () => {
    const many = Array.from({ length: 12 }, (_, i) => `gene-${i}`).join(',');
    expect(panelQueries(emptyPathogenForm, many)).toHaveLength(MAX_GENES);
    expect(genesLeftOut(many)).toBe(12 - MAX_GENES);
    expect(genesLeftOut('blaNDM-1')).toBe(0);
  });
});

describe('the panel is ordered so the rows that matter are read first', () => {
  it('puts what was found first, most first', () => {
    const ordered = orderPanel([
      row({ gene: 'vanA', count: 0 }),
      row({ gene: 'mcr-1', count: 3 }),
      row({ gene: 'blaNDM-1', count: 11 }),
    ]);
    expect(ordered.map((r) => r.gene)).toEqual(['blaNDM-1', 'mcr-1', 'vanA']);
  });

  it('keeps a query that did not come back out of the zeroes', () => {
    const ordered = orderPanel([
      row({ gene: 'vanA', count: null, silent: 2, complete: false }),
      row({ gene: 'mcr-1', count: 0 }),
      row({ gene: 'blaNDM-1', count: 4 }),
    ]);
    // A query with no answer is not a zero: read as one it would say "not circulating".
    expect(ordered.map((r) => r.gene)).toEqual(['blaNDM-1', 'mcr-1', 'vanA']);
    expect(ordered[2].count).toBeNull();
  });

  it('orders the not-found rows by name, so the list does not shuffle between runs', () => {
    const ordered = orderPanel([row({ gene: 'vanA' }), row({ gene: 'mcr-1' })]);
    expect(ordered.map((r) => r.gene)).toEqual(['mcr-1', 'vanA']);
  });

  it('changes nothing about the rows it was given', () => {
    const rows = [row({ gene: 'a', count: 1 }), row({ gene: 'b', count: 2 })];
    const before = JSON.stringify(rows);
    orderPanel(rows);
    expect(JSON.stringify(rows)).toBe(before);
  });
});

describe('the panel does not claim to be whole when it is not', () => {
  it('is complete only when every row answered and every node replied', () => {
    expect(panelIsComplete([row({ gene: 'a', count: 2 }), row({ gene: 'b' })])).toBe(true);
    expect(
      panelIsComplete([row({ gene: 'a', count: 2 }), row({ gene: 'b', silent: 1, complete: false })]),
    ).toBe(false);
    expect(panelIsComplete([row({ gene: 'a', count: null, complete: true })])).toBe(false);
  });

  it('claims nothing at all with no rows', () => {
    expect(panelIsComplete([])).toBe(false);
  });
});
