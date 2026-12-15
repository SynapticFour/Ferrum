import type { DrsObject } from '@/api/types';

export type DrsStorageKind = 'managed' | 'url' | 'unknown';

function accessUrl(obj: DrsObject): string {
  const am = obj.access_methods?.find((m) => m.type === 'https');
  return am?.access_url?.url ?? '';
}

/** Lower-case host of an http(s) URL, or '' when the string is not one. */
function urlHost(url: string): string {
  try {
    const u = new URL(url);
    return u.protocol === 'http:' || u.protocol === 'https:' ? u.hostname.toLowerCase() : '';
  } catch {
    return '';
  }
}

/** Whether Ferrum stores bytes (MinIO/local) vs external URL reference only. */
export function drsStorageKind(obj: DrsObject): DrsStorageKind {
  const backend = obj.storage_backend?.toLowerCase();
  if (backend === 'url') return 'url';
  if (backend === 's3' || backend === 'local' || backend === 'minio') return 'managed';

  const url = accessUrl(obj);
  // Managed objects are served via Ferrum DRS stream/access endpoints.
  if (url.includes('/ga4gh/drs/v1/objects/') || url.includes('/api/v1/drs/objects/')) return 'managed';

  const desc = (obj.description ?? '').toLowerCase();
  const name = (obj.name ?? '').toLowerCase();
  if (desc.includes('url pointer') || desc.includes('not a bam') || desc.includes('not a vcf')) {
    return 'url';
  }
  if (name.includes('readme') || name.includes('external alignment')) return 'url';
  const host = urlHost(url);
  if (
    host &&
    (/(^|\.)1000genomes\./.test(host) ||
      host === 'raw.githubusercontent.com' ||
      host.startsWith('ftp.'))
  ) {
    return 'url';
  }
  if (url.startsWith('http')) return 'managed';
  // Ingested objects without URL metadata are Ferrum-managed.
  if (obj.storage_backend) return 'managed';
  return 'unknown';
}

export function isUrlBackedDrsObject(obj: DrsObject | undefined): boolean {
  return !!obj && drsStorageKind(obj) === 'url';
}
