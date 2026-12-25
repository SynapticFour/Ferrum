/**
 * Pathogen search on the Beacon (F1): form values -> Beacon v2 filters, and the parts
 * of the answer the UI shows. Filter ids and operators follow docs/GA4GH.md
 * ("Pathogen queries").
 */

export interface PathogenSearchForm {
  /** `NCBITaxon:<id>` from /filtering_terms, or empty. */
  taxon: string;
  serotype: string;
  amrGene: string;
  /** ISO day `YYYY-MM-DD` or empty. */
  collectedFrom: string;
  collectedTo: string;
  /** ISO 3166-1 alpha-2, any case, or empty. */
  country: string;
  /** Host name (e.g. `Homo sapiens`) or `NCBITaxon:<id>`, or empty. */
  host: string;
  sampleType: string;
}

export const emptyPathogenForm: PathogenSearchForm = {
  taxon: '',
  serotype: '',
  amrGene: '',
  collectedFrom: '',
  collectedTo: '',
  country: '',
  host: '',
  sampleType: '',
};

export type BeaconFilter =
  | { id: string }
  | { id: string; operator: string; value: string };

export type PathogenFormError =
  | 'needOne'
  | 'badDate'
  | 'dateOrder'
  | 'badCountry'
  | 'badTaxon';

const ISO_DAY = /^\d{4}-\d{2}-\d{2}$/;

function validDay(v: string): boolean {
  if (!ISO_DAY.test(v)) return false;
  const d = new Date(`${v}T00:00:00Z`);
  return !Number.isNaN(d.getTime()) && d.toISOString().slice(0, 10) === v;
}

/** Beacon v2 filters for the form, or the first problem with it. */
export function buildPathogenFilters(
  form: PathogenSearchForm,
): { filters: BeaconFilter[] } | { error: PathogenFormError } {
  const f = Object.fromEntries(
    Object.entries(form).map(([k, v]) => [k, String(v ?? '').trim()]),
  ) as unknown as PathogenSearchForm;
  const filters: BeaconFilter[] = [];

  if (f.taxon) {
    if (!/^NCBITaxon:\d+$/.test(f.taxon)) return { error: 'badTaxon' };
    filters.push({ id: f.taxon });
  }
  if (f.serotype) filters.push({ id: 'serotype', operator: '=', value: f.serotype });
  if (f.amrGene) filters.push({ id: 'amrGene', operator: '=', value: f.amrGene });
  for (const d of [f.collectedFrom, f.collectedTo]) {
    if (d && !validDay(d)) return { error: 'badDate' };
  }
  if (f.collectedFrom && f.collectedTo && f.collectedFrom > f.collectedTo) {
    return { error: 'dateOrder' };
  }
  if (f.collectedFrom) {
    filters.push({ id: 'collectionDate', operator: '>=', value: f.collectedFrom });
  }
  if (f.collectedTo) {
    filters.push({ id: 'collectionDate', operator: '<=', value: f.collectedTo });
  }
  if (f.country) {
    if (!/^[A-Za-z]{2}$/.test(f.country)) return { error: 'badCountry' };
    filters.push({ id: 'country', operator: '=', value: f.country.toUpperCase() });
  }
  if (f.host) filters.push({ id: 'host', operator: '=', value: f.host });
  if (f.sampleType) filters.push({ id: 'sampleType', operator: '=', value: f.sampleType });

  if (filters.length === 0) return { error: 'needOne' };
  return { filters };
}

/** Request body for POST /ga4gh/beacon/v2/g_variants or /api/v1/beacon/federated/g_variants. */
export function pathogenQueryBody(filters: BeaconFilter[]) {
  return {
    meta: { apiVersion: 'v2.0.0' },
    query: { filters, requestedGranularity: 'count' },
  };
}

export interface PeerAnswer {
  peer: string;
  exists?: boolean | null;
  count?: number | null;
  error?: string | null;
}

export interface PathogenAnswer {
  exists: boolean;
  count: number | null;
  referenceGenome: string | null;
  local: { exists?: boolean | null; count?: number | null } | null;
  peers: PeerAnswer[];
  warnings: string[];
}

/** Read the parts of a Beacon v2 variant response the pathogen search shows. */
export function readPathogenAnswer(res: unknown): PathogenAnswer {
  const r = (res ?? {}) as Record<string, any>;
  const summary = r.responseSummary ?? {};
  const info = r.info ?? {};
  const fed = info.federation ?? {};
  const ref = info.referenceGenome;
  return {
    exists: summary.exists === true,
    count: typeof summary.numTotalResults === 'number' ? summary.numTotalResults : null,
    referenceGenome:
      typeof ref === 'string' ? ref : typeof ref?.id === 'string' ? ref.id : null,
    local: fed.local ?? null,
    peers: Array.isArray(fed.peerResults) ? fed.peerResults : [],
    warnings: Array.isArray(fed.warnings) ? fed.warnings.map(String) : [],
  };
}

export interface TaxonTerm {
  id: string;
  label: string;
}

/** The organisms this Beacon holds, from GET /filtering_terms. */
export function taxonTerms(res: unknown): TaxonTerm[] {
  const terms = (res as any)?.response?.filteringTerms;
  if (!Array.isArray(terms)) return [];
  return terms
    .filter((t: any) => typeof t?.id === 'string' && t.id.startsWith('NCBITaxon:'))
    .map((t: any) => ({ id: t.id, label: typeof t.label === 'string' ? t.label : t.id }))
    .sort((a: TaxonTerm, b: TaxonTerm) => a.label.localeCompare(b.label));
}

/** How much of the network actually answered the question. */
export interface FederationCoverage {
  /** Nodes that returned a number or a yes/no. */
  answered: number;
  /** Nodes that were asked and did not answer. */
  silent: number;
  /** True when every node asked gave an answer. */
  complete: boolean;
}

/**
 * What a federated count is a count *of*.
 *
 * A number from a federation is only as complete as the nodes that replied, and an
 * absence is not an absence at all when part of the network was silent. Until now a node
 * that failed was listed quietly below the headline while the headline read like the
 * whole picture -- so "not found" could mean "not circulating here" or "two labs did not
 * answer", and nothing on the screen told them apart. For surveillance those are
 * different claims, and only one of them is safe to act on.
 */
export function federationCoverage(answer: PathogenAnswer): FederationCoverage {
  const silent = answer.peers.filter((p) => p.error).length;
  const answered = answer.peers.length - silent + (answer.local ? 1 : 0);
  return { answered, silent, complete: silent === 0 };
}
