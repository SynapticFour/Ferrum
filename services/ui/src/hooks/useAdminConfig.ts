import { useQuery } from '@tanstack/react-query';
import { apiGet } from '@/api/client';

export interface SanitizedAuth {
  mode?: string;
  require_auth?: boolean;
  broker_public_url?: string;
  broker_login_url?: string;
}

export interface SanitizedConfig {
  /** Where the pages explaining this system are served, if the deployment has them. */
  docs_url?: string;
  bind?: string;
  database?: { driver?: string; url_set?: boolean; run_migrations?: boolean; max_connections?: number };
  storage?: { backend?: string; s3_endpoint?: string; s3_bucket?: string };
  services?: {
    enable_drs?: boolean;
    enable_wes?: boolean;
    enable_tes?: boolean;
    enable_trs?: boolean;
    enable_beacon?: boolean;
    enable_passports?: boolean;
    enable_crypt4gh?: boolean;
    /** Gateway has Crypt4GH key dir — ingest encrypt-on-upload will work. */
    crypt4gh_ingest_ready?: boolean;
  };
  compute?: {
    tes_backend?: string;
    wes_trs_auto_register?: boolean;
    /** `FERRUM_TES_ALLOWED_IMAGES`. Omitted or empty when the deployment does not restrict images. */
    tes_allowed_images?: string[];
  };
  ingest?: { max_upload_bytes?: number; max_chunk_bytes?: number };
  discovery?: {
    enabled?: boolean;
    auto_register?: boolean;
    service_registry_url?: string;
    registration_base_url?: string;
  };
  auth?: SanitizedAuth;
  /** `FERRUM_UI_ASSISTANT_URL`. Omitted when unset. Not a secret. */
  assistant_url?: string;
  /** `FERRUM_UI_HOME_URL`. Where this interface was opened from; omitted when unset. */
  home_url?: string;
  deployment_mode?: string;
  message?: string;
}

export function useAdminConfig() {
  return useQuery({
    queryKey: ['admin', 'config'],
    queryFn: () => apiGet<SanitizedConfig>('/admin/config'),
    staleTime: 60_000,
    retry: false,
  });
}

export function isNoopExecutor(config?: SanitizedConfig | null): boolean {
  if (!config) return false;
  const backend = config.compute?.tes_backend?.toLowerCase();
  return backend === 'noop';
}

/** Public demo: docker TES + Passport — usually digest-allowlisted (Contabo). */
export function isAllowlistedDockerTes(config?: SanitizedConfig | null): boolean {
  if (!config) return false;
  const backend = config.compute?.tes_backend?.toLowerCase();
  return backend === 'docker' && Boolean(config.auth?.require_auth);
}

/** Show honesty banner for noop or public allowlisted docker TES. */
export function showComputeHonestyBanner(config?: SanitizedConfig | null): boolean {
  return isNoopExecutor(config) || isAllowlistedDockerTes(config);
}

export function isCrypt4ghIngestReady(config?: SanitizedConfig | null): boolean {
  return config?.services?.crypt4gh_ingest_ready === true;
}

/** i18n key for why encrypt-on-upload is disabled on this deployment. */
export function crypt4ghUnavailableMessageKey(
  config?: SanitizedConfig | null,
): 'data.encryptUnavailableRemote' | 'data.encryptUnavailableLocal' {
  if (config?.auth?.require_auth) return 'data.encryptUnavailableRemote';
  return 'data.encryptUnavailableLocal';
}
