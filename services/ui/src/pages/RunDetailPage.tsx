import { lazy, Suspense, useState } from 'react';
import { Link, useNavigate, useParams } from '@tanstack/react-router';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { runReference } from '@/lib/runReference';
import { assistantQueryUrl, resolveAssistantUrl } from '@/lib/assistantUrl';
import { ExplainLink } from '@/components/ExplainLink';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { apiGet, apiGetText, apiPost } from '@/api/client';
import { RunLineageTab } from '@/components/RunLineageTab';
import { RunResultsTab } from '@/components/RunResultsTab';
import { Button } from '@/components/ui/button';
import { LiveLogViewer } from '@/components/LiveLogViewer';
import { ArrowLeft, RotateCw, Users, Share2, Check, BookOpen } from 'lucide-react';
import { WorkflowStateBadge } from '@/components/WorkflowStateBadge';
import { NoopExecutorBanner } from '@/components/NoopExecutorBanner';
import { useLiveRunLogs } from '@/hooks/useIngestJobs';
import { ProblemReportPanel } from '@/components/ProblemReportPanel';
import { useI18n } from '@/i18n/I18nProvider';
import { useAdminConfig } from '@/hooks/useAdminConfig';
import { runNarrative } from '@/lib/runNarrative';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog';

const RunMetricsTab = lazy(() =>
  import('@/components/RunMetricsTab').then((m) => ({ default: m.RunMetricsTab })),
);

interface RunLog {
  run_id: string;
  state: string;
  resumed_from_run_id?: string | null;
  tags?: Record<string, string>;
  request?: { workflow_type?: string; workflow_url?: string };
  run_log?: { stdout?: string; stderr?: string };
}

export function RunDetailPage() {
  const { t } = useI18n();
  const navigate = useNavigate();
  const params = useParams({ strict: false }) as { runId?: string };
  const id = params.runId ?? '';
  const queryClient = useQueryClient();

  const { data: run, isLoading, error } = useQuery({
    queryKey: ['wes', 'run', id],
    queryFn: () => apiGet<RunLog>(`/ga4gh/wes/v1/runs/${encodeURIComponent(id)}`),
    enabled: !!id,
    refetchInterval: (q) => {
      const state = q.state.data?.state;
      if (state === 'RUNNING' || state === 'QUEUED' || state === 'INITIALIZING') return 3000;
      return false;
    },
  });

  const isActive =
    run?.state === 'RUNNING' || run?.state === 'QUEUED' || run?.state === 'INITIALIZING';
  const { lines: liveLines, unavailable: liveUnavailable } = useLiveRunLogs(id, !!isActive);

  const { data: storedStdout } = useQuery({
    queryKey: ['wes', 'run', id, 'stdout'],
    queryFn: () => apiGetText(`/api/v1/wes/runs/${encodeURIComponent(id)}/logs/stdout`),
    enabled: !!id && !isActive,
    retry: false,
  });

  const { data: storedStderr } = useQuery({
    queryKey: ['wes', 'run', id, 'stderr'],
    queryFn: () => apiGetText(`/api/v1/wes/runs/${encodeURIComponent(id)}/logs/stderr`),
    enabled: !!id && !isActive,
    retry: false,
  });

  const resumeMutation = useMutation({
    mutationFn: (body?: { override_params?: Record<string, unknown> }) =>
      apiPost<{ run_id: string; resumed_from: string; cached_tasks: number; tasks_to_rerun: number; estimated_time_saved: string }>(
        `/api/v1/wes/runs/${encodeURIComponent(id)}/resume`,
        body ?? {},
      ),
    onSuccess: (data) => {
      queryClient.invalidateQueries({ queryKey: ['wes', 'runs'] });
      void (navigate as (opts: { to: string }) => void)({ to: `/workflows/runs/${data.run_id}` });
    },
  });

  if (!id) return <p className="text-muted-foreground">{t('run.noId')}</p>;
  if (isLoading) return <p className="text-muted-foreground">{t('common.loading')}</p>;
  if (error || !run) return <p className="text-destructive">{t('run.notFound')}</p>;

  const terminalStates = ['COMPLETE', 'EXECUTOR_ERROR', 'SYSTEM_ERROR', 'CANCELED'];
  const canResume = terminalStates.includes(run.state);
  const cohortId = run.tags?.cohort_id;
  const cohortSampleId = run.tags?.sample_id;

  const staticLines = [
    ...(storedStdout?.split('\n').filter((l) => l.length > 0) ?? []),
    ...(storedStderr?.split('\n').filter((l) => l.length > 0) ?? []),
  ];
  const displayLines = liveLines.length > 0 ? liveLines : staticLines;
  const defaultTab = run.state === 'COMPLETE' ? 'results' : 'log';

  const failedRun = run.state === 'EXECUTOR_ERROR' || run.state === 'SYSTEM_ERROR';
  const stderrTail = storedStderr?.trim().slice(-1200);

  return (
    <div className="space-y-6">
      <NoopExecutorBanner />
      <div className="flex items-center gap-2 flex-wrap">
        <Button variant="ghost" size="icon" asChild>
          <Link to={'/workflows' as any}>
            <ArrowLeft className="h-4 w-4" />
          </Link>
        </Button>
        {/* The id already begins with "run-", so the word in front of it read as a
            stutter: "Run run-7f3a2b". It is set in mono because it is a value to copy. */}
        <h1 className="font-mono text-2xl font-bold">{run.run_id}</h1>
        <WorkflowStateBadge state={run.state as 'RUNNING' | 'COMPLETE' | 'QUEUED'} />
        <ShareRun run={run} />
        <ReadAboutWorkflow run={run} />
        <ExplainLink subject="runs" />
        {run.resumed_from_run_id && (
          <span className="text-sm text-muted-foreground">
            {t('run.resumedFrom')}{' '}
            <Link to={'/workflows/runs/' + run.resumed_from_run_id} className="text-primary underline">
              {run.resumed_from_run_id}
            </Link>
          </span>
        )}
        {cohortId && (
          <span className="inline-flex items-center gap-1.5 text-sm text-muted-foreground">
            <Users className="h-3.5 w-3.5" />
            {t('run.fromCohort')}{' '}
            <Link to={`/cohorts/${cohortId}` as any} className="text-primary underline font-medium">
              {cohortId}
            </Link>
            {cohortSampleId && (
              <span>
                · {t('run.cohortSample')}: <span className="font-mono text-xs">{cohortSampleId}</span>
              </span>
            )}
          </span>
        )}
        {canResume && (
          <Dialog>
            <DialogTrigger asChild>
              <Button variant="outline" size="sm">
                <RotateCw className="mr-2 h-4 w-4" />
                {run.state === 'COMPLETE' ? t('run.rerun') : t('run.resume')}
              </Button>
            </DialogTrigger>
            <DialogContent>
              <DialogHeader>
                <DialogTitle>
                  {run.state === 'COMPLETE' ? t('run.rerunTitle') : t('run.resumeTitle')}
                </DialogTitle>
                <DialogDescription>{t('run.rerunDesc')}</DialogDescription>
              </DialogHeader>
              <DialogFooter>
                <Button onClick={() => resumeMutation.mutate(undefined)} disabled={resumeMutation.isPending}>
                  {resumeMutation.isPending ? t('run.creating') : t('common.confirm')}
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        )}
      </div>
      <RunStory state={run.state} />
      {failedRun && (
        <ProblemReportPanel
          errorMessage={t(runNarrative(run.state).key)}
          context="wes-run"
          lastApi={{ method: 'GET', path: `/ga4gh/wes/v1/runs/${id}/status` }}
          extra={{
            run_id: run.run_id,
            workflow_type: run.request?.workflow_type,
            workflow_url: run.request?.workflow_url,
            stderr_tail: stderrTail || undefined,
          }}
        />
      )}
      <Tabs defaultValue={defaultTab}>
        <TabsList>
          <TabsTrigger value="log">{isActive ? t('run.liveLog') : t('run.log')}</TabsTrigger>
          <TabsTrigger value="results">{t('run.results')}</TabsTrigger>
          <TabsTrigger value="metrics">{t('run.metrics')}</TabsTrigger>
          <TabsTrigger value="lineage">{t('run.lineage')}</TabsTrigger>
        </TabsList>
        <TabsContent value="log">
          <Card>
            <CardHeader>
              <CardTitle>{isActive ? t('run.liveLog') : t('run.runLog')}</CardTitle>
              {run.request?.workflow_url && (
                <p className="text-sm text-muted-foreground truncate">{run.request.workflow_url}</p>
              )}
              {isActive && liveUnavailable && liveLines.length === 0 && (
                <p className="text-xs text-amber-600 dark:text-amber-400">{t('run.streamUnavailable')}</p>
              )}
            </CardHeader>
            <CardContent>
              <LiveLogViewer lines={displayLines} maxHeight="24rem" />
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="results">
          <RunResultsTab runId={id} />
        </TabsContent>
        <TabsContent value="metrics">
          <Suspense fallback={<p className="text-muted-foreground">{t('common.loading')}</p>}>
            <RunMetricsTab runId={id} />
          </Suspense>
        </TabsContent>
        <TabsContent value="lineage">
          <RunLineageTab runId={id} />
        </TabsContent>
      </Tabs>
    </div>
  );
}

/**
 * One line saying what the run is doing, under the badge.
 *
 * The badge carries the WES state, which is the right word for a log or a bug report and
 * the wrong one for someone waiting. This says what that state means for them, and what
 * they can do about it where there is anything to do.
 */
/**
 * What to send a colleague who asks which run a result came from.
 *
 * A run id alone does not say what was run or whether it finished; this copies the whole
 * reference, built only from what the page actually knows.
 */
/**
 * Reading up on the workflow without losing the run.
 *
 * The study that asked for background material during the analysis asked for it *during*:
 * four of twelve wanted somewhere to read without leaving what they were doing. The
 * assistant already opens on a Beacon variant; a person watching a run had no such way in,
 * and the workflow's name is exactly what they would type.
 *
 * It opens in a new tab rather than a panel inside this page. A panel would need the
 * assistant's session to survive being framed by another origin, or the gateway to proxy
 * its API so the call is same-origin -- neither is interface work, and a frame that loads
 * empty for anyone not already signed in to the assistant is worse than a link.
 */
function ReadAboutWorkflow({ run }: { run: RunLog }) {
  const { t } = useI18n();
  const { data: config } = useAdminConfig();
  const href = assistantQueryUrl(
    resolveAssistantUrl(config?.assistant_url, import.meta.env.VITE_ASSISTANT_URL),
    run.request?.workflow_type ? `${run.request.workflow_type} workflow` : '',
  );
  if (!href) return null;
  return (
    <a
      className="text-muted-foreground hover:text-foreground inline-flex items-center gap-1.5 text-sm underline"
      href={href}
      target="_blank"
      rel="noopener noreferrer"
      data-testid="read-about-workflow"
    >
      <BookOpen className="h-3.5 w-3.5" />
      {t('run.readAbout')}
    </a>
  );
}

function ShareRun({ run }: { run: RunLog }) {
  const { t } = useI18n();
  const [copied, setCopied] = useState(false);
  const reference = runReference({
    runId: run.run_id,
    workflowName: run.request?.workflow_type,
    workflowUrl: run.request?.workflow_url,
    state: run.state,
    origin: typeof window === 'undefined' ? '' : window.location.origin,
  });
  if (!reference) return null;
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className="gap-1.5"
      data-testid="share-run"
      title={reference}
      onClick={() => {
        void navigator.clipboard
          .writeText(reference)
          .then(() => {
            setCopied(true);
            window.setTimeout(() => setCopied(false), 2000);
          })
          .catch(() => setCopied(false));
      }}
    >
      {copied ? <Check className="h-3.5 w-3.5" /> : <Share2 className="h-3.5 w-3.5" />}
      {copied ? t('run.shareCopied') : t('run.share')}
    </Button>
  );
}

function RunStory({ state }: { state: string }) {
  const { t } = useI18n();
  const narrative = runNarrative(state);
  const toneClass =
    narrative.tone === 'failed'
      ? 'text-destructive'
      : narrative.tone === 'done'
        ? 'text-foreground'
        : 'text-muted-foreground';
  return (
    <p className="text-sm" data-testid="run-story">
      <span className={toneClass}>{t(narrative.key)}</span>
      {narrative.nextKey && (
        <span className="text-muted-foreground"> {t(narrative.nextKey)}</span>
      )}
    </p>
  );
}
