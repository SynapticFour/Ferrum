import { useI18n } from '@/i18n/I18nProvider';
import { safeHttpUrl } from '@/lib/assistantUrl';
import { cn } from '@/lib/utils';
import { Bot } from 'lucide-react';

/** External assistant link. Renders nothing when the URL is empty or not http(s). */
export function AssistantNavLink({ url, className }: { url: string; className?: string }) {
  const { t } = useI18n();
  const href = safeHttpUrl(url);
  if (!href) return null;

  return (
    <a
      href={href}
      target="_blank"
      rel="noopener noreferrer"
      data-testid="assistant-nav-link"
      className={cn(
        'flex items-center gap-3 rounded-md px-3 py-2 text-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground',
        className,
      )}
    >
      <Bot className="h-4 w-4 shrink-0" />
      {t('nav.assistant')}
    </a>
  );
}
