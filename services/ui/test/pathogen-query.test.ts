import { describe, expect, it } from 'vitest';
import {
  buildPathogenFilters,
  emptyPathogenForm,
  pathogenQueryBody,
  readPathogenAnswer,
  taxonTerms,
} from '@/lib/pathogenQuery';

describe('pathogen search filters (F1)', () => {
  it('needs at least one criterion', () => {
    expect(buildPathogenFilters(emptyPathogenForm)).toEqual({ error: 'needOne' });
  });

  it('maps every field to the documented Beacon filter', () => {
    const out = buildPathogenFilters({
      taxon: 'NCBITaxon:666',
      serotype: 'O1',
      amrGene: 'blaNDM-1',
      collectedFrom: '2008-01-01',
      collectedTo: '2009-12-31',
      country: 'ke',
      host: ' Homo sapiens ',
      sampleType: 'stool',
    });
    expect(out).toEqual({
      filters: [
        { id: 'NCBITaxon:666' },
        { id: 'serotype', operator: '=', value: 'O1' },
        { id: 'amrGene', operator: '=', value: 'blaNDM-1' },
        { id: 'collectionDate', operator: '>=', value: '2008-01-01' },
        { id: 'collectionDate', operator: '<=', value: '2009-12-31' },
        { id: 'country', operator: '=', value: 'KE' },
        { id: 'host', operator: '=', value: 'Homo sapiens' },
        { id: 'sampleType', operator: '=', value: 'stool' },
      ],
    });
  });

  it('refuses what the Beacon would refuse', () => {
    const f = { ...emptyPathogenForm };
    expect(buildPathogenFilters({ ...f, collectedFrom: '2009' })).toEqual({ error: 'badDate' });
    expect(buildPathogenFilters({ ...f, collectedFrom: '2009-02-30' })).toEqual({ error: 'badDate' });
    expect(buildPathogenFilters({ ...f, collectedFrom: '2010-01-01', collectedTo: '2009-01-01' })).toEqual({
      error: 'dateOrder',
    });
    expect(buildPathogenFilters({ ...f, country: 'Kenya' })).toEqual({ error: 'badCountry' });
    expect(buildPathogenFilters({ ...f, taxon: 'Vibrio' })).toEqual({ error: 'badTaxon' });
  });

  it('asks for a count', () => {
    expect(pathogenQueryBody([{ id: 'NCBITaxon:666' }]).query.requestedGranularity).toBe('count');
  });
});

describe('pathogen answer', () => {
  it('reads count, reference genome and per-peer answers', () => {
    const a = readPathogenAnswer({
      responseSummary: { exists: true, numTotalResults: 3 },
      info: {
        referenceGenome: 'vibrio-cholerae-n16961',
        federation: {
          local: { exists: true, count: 2 },
          peerResults: [{ peer: 'edge-ny', exists: true, count: 1, error: null }],
          warnings: ['peer x timed out'],
        },
      },
    });
    expect(a).toEqual({
      exists: true,
      count: 3,
      referenceGenome: 'vibrio-cholerae-n16961',
      local: { exists: true, count: 2 },
      peers: [{ peer: 'edge-ny', exists: true, count: 1, error: null }],
      warnings: ['peer x timed out'],
    });
  });

  it('copes with a plain local answer', () => {
    const a = readPathogenAnswer({ responseSummary: { exists: false } });
    expect(a.count).toBeNull();
    expect(a.peers).toEqual([]);
    expect(a.local).toBeNull();
  });

  it('lists the organisms from /filtering_terms, sorted by name', () => {
    const terms = taxonTerms({
      response: {
        filteringTerms: [
          { type: 'ontologyTerm', id: 'NCBITaxon:666', label: 'Vibrio cholerae' },
          { type: 'alphanumeric', id: 'country' },
          { type: 'ontologyTerm', id: 'NCBITaxon:573', label: 'Klebsiella pneumoniae' },
        ],
      },
    });
    expect(terms.map((t) => t.id)).toEqual(['NCBITaxon:573', 'NCBITaxon:666']);
  });
});
