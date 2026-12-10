import { Button } from '@/components/ui/button';
import { useI18n } from '@/i18n/I18nProvider';
import type { AnalysisToolOffer } from '@/lib/analysisTools';
import { Loader2 } from 'lucide-react';

export function AllowlistedAnalyses({
  tools,
  onRun,
  pendingId,
  message,
}: {
  tools: AnalysisToolOffer[];
  onRun?: (offer: AnalysisToolOffer) => void;
  pendingId?: string | null;
  message?: string | null;
}) {
  const { t } = useI18n();
  if (!tools.length) return null;

  return (
    <section className="space-y-3" data-testid="allowlisted-analyses">
      <div>
        <h2 className="text-lg font-semibold tracking-tight">{t('workflows.allowlistedTitle')}</h2>
        <p className="text-sm text-muted-foreground">{t('workflows.allowlistedHint')}</p>
      </div>
      <ul className="grid gap-3 md:grid-cols-2">
        {tools.map((offer) => {
          const name = t(offer.tool.nameKey);
          const pending = pendingId === offer.tool.id;
          return (
            <li
              key={offer.tool.id}
              data-testid={`analysis-${offer.tool.id}`}
              className="rounded-lg border border-border p-4"
            >
              <p className="font-medium">{name}</p>
              <p className="mt-1 text-sm text-muted-foreground">{t(offer.tool.descriptionKey)}</p>
              <p className="mt-2 truncate font-mono text-xs text-muted-foreground">{offer.image}</p>
              <Button
                className="mt-3"
                size="sm"
                disabled={pending || !onRun}
                aria-label={t('workflows.allowlistedRun', { name })}
                onClick={() => onRun?.(offer)}
              >
                {pending && <Loader2 className="mr-2 h-4 w-4 animate-spin" />}
                {t('workflows.allowlistedRun', { name })}
              </Button>
            </li>
          );
        })}
      </ul>
      {message && <p className="text-sm text-muted-foreground">{message}</p>}
    </section>
  );
}
