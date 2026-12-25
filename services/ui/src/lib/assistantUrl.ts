/** http(s) only. Anything else is treated as unconfigured so the nav link stays hidden. */
export function safeHttpUrl(value?: string | null): string {
  const trimmed = (value ?? '').trim();
  if (!trimmed) return '';
  try {
    const url = new URL(trimmed);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return '';
    return url.toString();
  } catch {
    return '';
  }
}

/** Prefer the gateway config URL. Fall back to a build-time value for a static host. */
export function resolveAssistantUrl(
  configUrl?: string | null,
  buildUrl?: string | null,
): string {
  const fromConfig = safeHttpUrl(configUrl);
  if (fromConfig) return fromConfig;
  return safeHttpUrl(buildUrl);
}

/**
 * The assistant, opened on a question that arose here.
 *
 * The literature assistant already sits in the navigation, and its search page already
 * takes a `q` parameter and runs with it. What was missing is the thing a study of
 * early-career genomics researchers asked for by name: background material available
 * *during* the analysis. Four of twelve wanted somewhere to read up without leaving what
 * they were doing; a link in the sidebar leaves them to retype the term they were
 * looking at, which is how context gets dropped at the door.
 *
 * Returns '' when there is nothing to open or nothing to ask, so a caller can hide the
 * link rather than render one that goes nowhere.
 */
export function assistantQueryUrl(base?: string | null, term?: string | null): string {
  const root = safeHttpUrl(base);
  const question = (term ?? '').trim();
  if (!root || !question) return '';
  const url = new URL('literature', root.endsWith('/') ? root : root + '/');
  url.searchParams.set('q', question);
  return url.toString();
}

/** The words to ask about for a variant the Beacon was just asked for. */
export function variantQuestion(
  referenceName?: string | null,
  start?: number | string | null,
  referenceBases?: string | null,
  alternateBases?: string | null,
): string {
  const chromosome = (referenceName ?? '').trim();
  const position = String(start ?? '').trim();
  const from = (referenceBases ?? '').trim();
  const to = (alternateBases ?? '').trim();
  if (!chromosome || !position) return '';
  const change = from && to ? ` ${from}>${to}` : '';
  return `chr${chromosome}:${position}${change}`;
}
