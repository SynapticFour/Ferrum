// SPDX-License-Identifier: Apache-2.0
/**
 * Asking about several resistance genes at once.
 *
 * The honest limit first: this Beacon takes a resistance gene as a *filter* and answers
 * with a count. It never says which genes a sample carries, so a findings view -- "which
 * resistance genes, how certain" -- cannot be built from it without inventing data, and
 * inventing it in a surveillance tool is the worst thing this product could do.
 *
 * What the endpoint can answer is the question a public-health user actually brings: of
 * the genes I am watching, which are here and how many. That is one query per gene, each
 * a real query whose number comes back from the node. This prepares those queries and
 * holds their answers side by side.
 *
 * Every row keeps its own coverage, because a federated count is only as complete as the
 * nodes that replied, and two rows of the same panel can have different coverage when a
 * peer answers one query and times out on the next.
 */
import type { PathogenSearchForm } from './pathogenQuery';

/** Genes a person is watching, as typed: comma, semicolon or newline separated. */
export function parseGeneList(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(/[,;\n]/)) {
    const gene = part.trim();
    if (!gene) continue;
    const key = gene.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(gene);
  }
  return out;
}

/** The most genes one panel asks about at a time. Each is a query against every peer. */
export const MAX_GENES = 8;

/** One form per gene, with everything else about the search held the same. */
export function panelQueries(form: PathogenSearchForm, raw: string): PathogenSearchForm[] {
  return parseGeneList(raw)
    .slice(0, MAX_GENES)
    .map((amrGene) => ({ ...form, amrGene }));
}

/** How many genes were asked for but left out of this panel. */
export function genesLeftOut(raw: string): number {
  return Math.max(0, parseGeneList(raw).length - MAX_GENES);
}

export interface PanelRow {
  gene: string;
  /** Matching samples, or null when the query did not come back. */
  count: number | null;
  /** Nodes that were asked and did not answer, for this gene's query. */
  silent: number;
  /** True when every node asked answered this one. */
  complete: boolean;
}

/**
 * Order a panel so the rows that matter are read first.
 *
 * Found genes come first, highest count first; then the ones that were not found; then
 * the ones whose query did not come back at all -- those are not zeroes and must not sit
 * among the zeroes, where they would read as "not circulating".
 */
export function orderPanel(rows: readonly PanelRow[]): PanelRow[] {
  const rank = (row: PanelRow) => (row.count === null ? 2 : row.count > 0 ? 0 : 1);
  return [...rows].sort((a, b) => {
    const byRank = rank(a) - rank(b);
    if (byRank !== 0) return byRank;
    if (rank(a) === 0) return (b.count ?? 0) - (a.count ?? 0);
    return a.gene.localeCompare(b.gene);
  });
}

/** What the panel as a whole can be said to show, without overstating it. */
export function panelIsComplete(rows: readonly PanelRow[]): boolean {
  return rows.length > 0 && rows.every((row) => row.complete && row.count !== null);
}
