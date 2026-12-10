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
