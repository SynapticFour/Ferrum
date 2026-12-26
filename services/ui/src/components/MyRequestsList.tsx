import { Badge } from '@/components/ui/badge';
import { useI18n } from '@/i18n/I18nProvider';
import { listState } from '@/lib/listState';
import { formatExpiresDay, type RequestAccessRow } from '@/lib/myRequests';

function statusVariant(status: string): 'default' | 'secondary' | 'destructive' {
  if (status === 'approved') return 'default';
  if (status === 'pending' || status === 'escalated') return 'secondary';
  return 'destructive';
}

export function MyRequestsList({
  adsConfigured,
  signedIn,
  loading = false,
  failed = false,
  rows,
}: {
  /** `null` while access status is still loading. */
  adsConfigured: boolean | null;
  signedIn: boolean;
  loading?: boolean;
  /** The request did not come back. Without this, a failure renders as "none". */
  failed?: boolean;
  rows: RequestAccessRow[];
}) {
  const { t } = useI18n();

  if (adsConfigured === null) {
    return <p className="text-sm text-muted-foreground">{t('common.loading')}</p>;
  }
  if (!adsConfigured) {
    return (
      <p className="text-sm text-muted-foreground" data-testid="requests-unconfigured">
        {t('access.requestsUnconfigured')}
      </p>
    );
  }
  if (!signedIn) {
    return (
      <p className="text-sm text-muted-foreground" data-testid="requests-sign-in">
        {t('access.requestsSignIn')}
      </p>
    );
  }
  const state = listState({ pending: loading, failed, count: rows.length });
  if (state === 'loading') {
    return <p className="text-sm text-muted-foreground">{t('common.loading')}</p>;
  }
  if (state === 'failed') {
    return (
      <p className="text-sm text-muted-foreground" data-testid="requests-failed" role="status">
        {t('common.loadFailed')}
      </p>
    );
  }
  if (state === 'empty') {
    return (
      <p className="text-sm text-muted-foreground" data-testid="requests-empty">
        {t('access.noRequests')}
      </p>
    );
  }

  return (
    <div className="overflow-x-auto" data-testid="requests-table">
      <table className="w-full text-sm">
        <thead>
          <tr className="border-b border-border text-left text-muted-foreground">
            <th className="py-2 pr-4 font-medium">{t('access.colRequest')}</th>
            <th className="py-2 pr-4 font-medium">{t('access.colStatus')}</th>
            <th className="py-2 pr-4 font-medium">{t('access.colDecidedBy')}</th>
            <th className="py-2 font-medium">{t('access.colExpires')}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.id} className="border-b border-border/60" data-testid="request-row">
              <td className="py-3 pr-4">
                <div className="font-medium">{row.label}</div>
                <div className="font-mono text-xs text-muted-foreground">{row.id}</div>
              </td>
              <td className="py-3 pr-4">
                <Badge variant={statusVariant(row.status)}>{row.status}</Badge>
              </td>
              <td className="py-3 pr-4">{row.decidedBy ?? t('access.notSet')}</td>
              <td className="py-3">{formatExpiresDay(row.expiresAt) ?? t('access.notSet')}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
