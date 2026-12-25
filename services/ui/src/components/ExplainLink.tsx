// SPDX-License-Identifier: Apache-2.0
import { BookOpen } from 'lucide-react';
import { useAdminConfig } from '@/hooks/useAdminConfig';
import { useI18n } from '@/i18n/I18nProvider';
import { glossaryUrl, resolveDocsUrl, type GlossarySubject } from '@/lib/glossary';

/**
 * A link to the one page that explains what this part of the interface is.
 *
 * It renders nothing when no documentation base is configured: a customer's own
 * installation should not quietly point at somebody else's site.
 */
export function ExplainLink({ subject }: { subject: GlossarySubject }) {
  const { t, locale } = useI18n();
  const { data: config } = useAdminConfig();
  const href = glossaryUrl(
    resolveDocsUrl(config?.docs_url, import.meta.env.VITE_DOCS_URL),
    subject,
    locale,
  );
  if (!href) return null;
  return (
    <a
      className="text-sm text-muted-foreground hover:text-foreground underline inline-flex items-center gap-1.5"
      href={href}
      target="_blank"
      rel="noopener noreferrer"
      data-testid={`explain-${subject}`}
    >
      <BookOpen className="h-3.5 w-3.5" />
      {t('common.whatIsThis')}
    </a>
  );
}
