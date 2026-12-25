import { Badge } from '@/components/ui/badge';
import type { WesState } from '@/api/types';
import { useRunStateLabel } from '@/i18n/I18nProvider';

const stateVariant: Record<WesState, 'default' | 'secondary' | 'destructive' | 'success' | 'warning' | 'outline'> = {
  UNKNOWN: 'outline',
  QUEUED: 'secondary',
  INITIALIZING: 'secondary',
  RUNNING: 'default',
  PAUSED: 'warning',
  COMPLETE: 'success',
  EXECUTOR_ERROR: 'destructive',
  SYSTEM_ERROR: 'destructive',
  CANCELED: 'outline',
  CANCELING: 'warning',
};

/**
 * The state as a person would say it.
 *
 * This printed the WES state verbatim -- EXECUTOR_ERROR in red, at the top of the page,
 * beside a sentence written to say the same thing in words anyone can read. The run list
 * already used the translated label; this did not, so the same run read one way in the
 * list and another on its own page. useRunStateLabel falls back to the raw state for any
 * state nobody has translated yet, so nothing goes blank.
 */
export function WorkflowStateBadge({ state }: { state: WesState }) {
  const label = useRunStateLabel();
  return <Badge variant={stateVariant[state] ?? 'outline'}>{label(state)}</Badge>;
}
