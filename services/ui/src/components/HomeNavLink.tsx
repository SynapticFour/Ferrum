import { useI18n } from '@/i18n/I18nProvider';
import { safeHttpUrl } from '@/lib/assistantUrl';
import { cn } from '@/lib/utils';
import { ArrowLeft } from 'lucide-react';

/**
 * The way back to wherever this interface was opened from.
 *
 * Opening Ferrum from the demo left a reader with no route back: the interface fills
 * the window, has its own navigation, and nothing in it mentions the site that launched
 * it. The browser's back button worked, but a person who followed two links inside the
 * interface first no longer trusts it to land anywhere useful -- and a demo that a
 * visitor cannot get out of is a demo they leave.
 *
 * Rendered only when the gateway names a home (FERRUM_UI_HOME_URL). A customer
 * deployment was not launched from anywhere, so it shows nothing rather than a button
 * promising a return that does not exist. Same discipline as the assistant link.
 */
export function HomeNavLink({ url, className }: { url: string; className?: string }) {
  const { t } = useI18n();
  const href = safeHttpUrl(url);
  if (!href) return null;

  return (
    <a
      href={href}
      data-testid="home-nav-link"
      className={cn(
        'flex items-center gap-3 rounded-md px-3 py-2 text-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground',
        className,
      )}
    >
      <ArrowLeft className="h-4 w-4 shrink-0" />
      {t('nav.backToDemo')}
    </a>
  );
}
