import { useState } from 'react';
import { LoadFailedNote } from '@/components/LoadFailedNote';
import { useQuery } from '@tanstack/react-query';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { apiGet, apiPost } from '@/api/client';
import { Bug, Loader2, Search } from 'lucide-react';
import { ErrorWithReport } from '@/components/ErrorWithReport';
import { useI18n } from '@/i18n/I18nProvider';
import { genesLeftOut, orderPanel, panelQueries, type PanelRow } from '@/lib/amrPanel';
import {
  buildPathogenFilters,
  federationCoverage,
  emptyPathogenForm,
  pathogenQueryBody,
  readPathogenAnswer,
  taxonTerms,
  type PathogenAnswer,
  type PathogenSearchForm,
} from '@/lib/pathogenQuery';

/**
 * Pathogen search on the Beacon (F1): organism from /filtering_terms plus the sample
 * metadata filters (collection date range, country, host, sample type), answered as a
 * count, locally or across the federation peers.
 */
export function PathogenSearchCard() {
  const { t } = useI18n();
  const [form, setForm] = useState<PathogenSearchForm>(emptyPathogenForm);
  const [federate, setFederate] = useState(false);
  const [loading, setLoading] = useState(false);
  const [answer, setAnswer] = useState<PathogenAnswer | null>(null);
  const [answeredFederated, setAnsweredFederated] = useState(false);
  // Watching several genes at once: one real query per gene, never a guess about which
  // genes a sample carries -- this Beacon answers counts, and inventing findings in a
  // surveillance tool is the worst thing this product could do.
  const [panelRows, setPanelRows] = useState<PanelRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [formError, setFormError] = useState<string | null>(null);

  const terms = useQuery({
    queryKey: ['beacon', 'filtering_terms'],
    queryFn: () => apiGet<unknown>('/ga4gh/beacon/v2/filtering_terms'),
    staleTime: 60_000,
  });
  const organisms = taxonTerms(terms.data);

  function set<K extends keyof PathogenSearchForm>(key: K, value: string) {
    setForm((f) => ({ ...f, [key]: value }));
    setFormError(null);
  }

  /** Ask about every gene in the field, one query each, and hold the answers side by side. */
  async function searchPanel() {
    const queries = panelQueries(form, form.amrGene);
    if (queries.length < 2) {
      return search();
    }
    setLoading(true);
    setError(null);
    setAnswer(null);
    setPanelRows(null);
    const path = federate ? '/api/v1/beacon/federated/g_variants' : '/ga4gh/beacon/v2/g_variants';
    const rows: PanelRow[] = [];
    for (const query of queries) {
      const built = buildPathogenFilters(query);
      if ('error' in built) {
        setFormError(t(`beacon.pathogen.errors.${built.error}`));
        setLoading(false);
        return;
      }
      try {
        const res = await apiPost<unknown>(path, pathogenQueryBody(built.filters));
        const parsed = readPathogenAnswer(res);
        const coverage = federationCoverage(parsed);
        rows.push({
          gene: query.amrGene,
          count: parsed.count ?? (parsed.exists ? null : 0),
          silent: coverage.silent,
          complete: coverage.complete,
        });
      } catch {
        // A query that did not come back is not a zero, and must never be shown as one.
        rows.push({ gene: query.amrGene, count: null, silent: 0, complete: false });
      }
    }
    setPanelRows(orderPanel(rows));
    setAnsweredFederated(federate);
    setLoading(false);
  }

  async function search() {
    setPanelRows(null);
    const built = buildPathogenFilters(form);
    if ('error' in built) {
      setFormError(t(`beacon.pathogen.errors.${built.error}`));
      return;
    }
    setLoading(true);
    setError(null);
    setAnswer(null);
    try {
      const path = federate ? '/api/v1/beacon/federated/g_variants' : '/ga4gh/beacon/v2/g_variants';
      const res = await apiPost<unknown>(path, pathogenQueryBody(built.filters));
      setAnswer(readPathogenAnswer(res));
      setAnsweredFederated(federate);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }

  const field = (key: keyof PathogenSearchForm, label: string, placeholder?: string, type = 'text') => (
    <div className="space-y-2">
      <Label htmlFor={`pathogen-${key}`}>{label}</Label>
      <Input
        id={`pathogen-${key}`}
        type={type}
        value={form[key]}
        placeholder={placeholder}
        onChange={(e) => set(key, e.target.value)}
      />
    </div>
  );

  return (
    <Card>
      <LoadFailedNote failed={terms.isError} />
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <Bug className="h-5 w-5" />
          {t('beacon.pathogen.title')}
        </CardTitle>
        <p className="text-sm text-muted-foreground">{t('beacon.pathogen.hint')}</p>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid gap-4 sm:grid-cols-3">
          <div className="space-y-2">
            <Label htmlFor="pathogen-taxon">{t('beacon.pathogen.organism')}</Label>
            <select
              id="pathogen-taxon"
              className="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm"
              value={form.taxon}
              onChange={(e) => set('taxon', e.target.value)}
            >
              <option value="">{t('beacon.pathogen.anyOrganism')}</option>
              {organisms.map((o) => (
                <option key={o.id} value={o.id}>
                  {o.label} ({o.id})
                </option>
              ))}
            </select>
            {terms.isSuccess && organisms.length === 0 && (
              <p className="text-xs text-muted-foreground">{t('beacon.pathogen.noOrganisms')}</p>
            )}
          </div>
          {field('serotype', t('beacon.pathogen.serotype'), 'Typhi')}
          {field('amrGene', t('beacon.pathogen.amrGene'), 'blaNDM-1, mcr-1, vanA')}
          {field('collectedFrom', t('beacon.pathogen.collectedFrom'), undefined, 'date')}
          {field('collectedTo', t('beacon.pathogen.collectedTo'), undefined, 'date')}
          {field('country', t('beacon.pathogen.country'), 'KE')}
          {field('host', t('beacon.pathogen.host'), 'Homo sapiens')}
          {field('sampleType', t('beacon.pathogen.sampleType'), 'stool')}
          <div className="flex items-end gap-2 pb-2">
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={federate} onChange={(e) => setFederate(e.target.checked)} />
              {t('beacon.federate')}
            </label>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <Button type="button" onClick={searchPanel} disabled={loading} className="gap-2">
            {loading ? <Loader2 className="h-4 w-4 animate-spin" /> : <Search className="h-4 w-4" />}
            {t('beacon.pathogen.search')}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => {
              setForm(emptyPathogenForm);
              setAnswer(null);
              setFormError(null);
              setError(null);
            }}
          >
            {t('beacon.pathogen.reset')}
          </Button>
        </div>
        {formError && <p className="text-sm text-destructive">{formError}</p>}
        {error && (
          <ErrorWithReport
            errorMessage={error}
            context="beacon-pathogen-query"
            lastApi={{
              method: 'POST',
              path: federate ? '/api/v1/beacon/federated/g_variants' : '/ga4gh/beacon/v2/g_variants',
            }}
          />
        )}
        {panelRows && (
          <div className="mt-3 rounded-md border p-3" data-testid="amr-panel">
            <table className="w-full text-sm">
              <thead>
                <tr className="text-muted-foreground text-left text-xs">
                  <th className="pb-1 font-normal">{t('beacon.pathogen.panelGene')}</th>
                  <th className="pb-1 font-normal">{t('beacon.pathogen.panelCount')}</th>
                </tr>
              </thead>
              <tbody>
                {panelRows.map((row) => (
                  <tr key={row.gene}>
                    <td className="py-0.5 font-mono">{row.gene}</td>
                    <td className="py-0.5">
                      {/* "at least 0" is true and reads like nonsense. A zero with a
                          node missing is not a zero -- it is "none where we could look",
                          which is the one distinction this table exists to keep. */}
                      {row.count === null
                        ? t('beacon.pathogen.panelNoAnswer')
                        : row.complete
                          ? row.count
                          : row.count === 0
                            ? t('beacon.pathogen.panelNoneAnswered')
                            : t('beacon.pathogen.panelAtLeast', { count: String(row.count) })}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            {genesLeftOut(form.amrGene) > 0 && (
              <p className="text-muted-foreground mt-2 text-xs">
                {t('beacon.pathogen.panelLeftOut', {
                  count: String(genesLeftOut(form.amrGene)),
                })}
              </p>
            )}
          </div>
        )}
        {answer && (() => {
          const coverage = federationCoverage(answer);
          return (
          <div
            className={
              answer.exists
                ? 'space-y-2 rounded-md border border-emerald-500/40 bg-emerald-500/10 px-4 py-3 text-sm'
                : 'space-y-2 rounded-md border border-border bg-muted/30 px-4 py-3 text-sm'
            }
          >
            <p className="font-medium">
              {answer.exists && coverage.complete &&
                t('beacon.pathogen.found', { count: String(answer.count ?? '≥1') })}
              {answer.exists && !coverage.complete &&
                t('beacon.pathogen.foundPartial', { count: String(answer.count ?? '≥1') })}
              {!answer.exists && coverage.complete && t('beacon.pathogen.notFound')}
              {!answer.exists && !coverage.complete && t('beacon.pathogen.notFoundPartial')}
            </p>
            {!coverage.complete && (
              <p className="font-normal" data-testid="coverage-warning">
                {t('beacon.pathogen.coverage', {
                  silent: String(coverage.silent),
                  asked: String(coverage.silent + coverage.answered),
                })}
              </p>
            )}
            {answer.referenceGenome && (
              <p className="text-muted-foreground">
                {t('beacon.pathogen.referenceGenome', { id: answer.referenceGenome })}
              </p>
            )}
            {answeredFederated && (answer.local || answer.peers.length > 0) && (
              <ul className="text-muted-foreground">
                {answer.local && (
                  <li>
                    {t('beacon.pathogen.thisNode')}: {String(answer.local.count ?? (answer.local.exists ? '≥1' : 0))}
                  </li>
                )}
                {answer.peers.map((p) => (
                  <li key={p.peer}>
                    {p.peer}:{' '}
                    {p.error
                      ? t('beacon.pathogen.peerError', { error: p.error })
                      : String(p.count ?? (p.exists ? '≥1' : 0))}
                  </li>
                ))}
              </ul>
            )}
            {answer.warnings.map((w) => (
              <p key={w} className="text-xs text-muted-foreground italic">
                {w}
              </p>
            ))}
          </div>
          );
        })()}
      </CardContent>
    </Card>
  );
}
