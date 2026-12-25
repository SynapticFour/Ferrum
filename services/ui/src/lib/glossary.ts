// SPDX-License-Identifier: Apache-2.0
/**
 * One page on the web for each thing this interface asks a person to understand.
 *
 * A user-centred study of early-career genomics researchers found 9 of 12 asking for
 * plain-language documentation and clearer errors, and 4 of 12 for somewhere to read
 * background while the analysis runs. The explanations exist -- each of these subjects has
 * a page written for someone meeting it for the first time -- but nothing in the product
 * pointed at them, so the two halves never met.
 *
 * Only subjects with a page of their own are listed. An entry whose page does not exist is
 * worse than no entry: a link that goes nowhere teaches a person not to follow the next
 * one.
 *
 * The base is configured per deployment, like the assistant's. With none set there is no
 * link, because a customer's own installation should not quietly point at somebody else's
 * site.
 */
import { safeHttpUrl } from './assistantUrl';

/** Subject key to the page that explains it. */
export const GLOSSARY = {
  access: 'access',
  architecture: 'architecture',
  audit: 'audit',
  beacon: 'beacon',
  conformance: 'conformance',
  credentials: 'credentials',
  directory: 'directory',
  drs: 'drs',
  runs: 'runs',
  serviceInfo: 'service-info',
} as const;

export type GlossarySubject = keyof typeof GLOSSARY;

/** The languages those pages are written in. Anything else reads them in English. */
const PAGE_LOCALES = new Set(['de', 'en', 'fr']);

/**
 * The page explaining this subject, in the reader's language where it exists.
 *
 * Returns '' when there is nothing to link to, so a caller renders no link rather than a
 * broken one.
 */
export function glossaryUrl(base: string | null | undefined, subject: GlossarySubject, locale: string): string {
  const root = safeHttpUrl(base);
  const slug = GLOSSARY[subject];
  if (!root || !slug) return '';
  const language = PAGE_LOCALES.has(locale) ? locale : 'en';
  const url = new URL(root);
  url.hash = '';
  url.search = '';
  url.pathname = url.pathname.replace(/\/+$/, '') + `/${language}/${slug}/`;
  return url.toString();
}

/** Prefer the gateway config value; fall back to a build-time one, as the assistant does. */
export function resolveDocsUrl(configUrl?: string | null, buildUrl?: string | null): string {
  return safeHttpUrl(configUrl) || safeHttpUrl(buildUrl);
}
