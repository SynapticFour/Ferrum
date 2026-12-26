import { useI18n } from '@/i18n/I18nProvider';

/**
 * Says that something on this view did not load.
 *
 * Views here default a query's data to an empty array, so a failed request renders as
 * an empty list -- and an empty list is a statement. The access list told a researcher
 * "You have not submitted any access requests" whenever the gateway was unreachable.
 * This note is the difference between "there is nothing" and "we could not ask", which
 * is the whole of it.
 *
 * It is a note and not an error page on purpose: the rest of the view usually loaded,
 * and throwing all of it away because one query failed would be a second wrong answer.
 */
export function LoadFailedNote({ failed }: { failed: boolean }) {
  const { t } = useI18n();
  if (!failed) return null;
  return (
    <p
      className="text-sm text-muted-foreground"
      data-testid="load-failed"
      role="status"
    >
      {t('common.loadFailed')}
    </p>
  );
}
