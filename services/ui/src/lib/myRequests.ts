import {
  getAccessRequest,
  listMyAccessRequests,
  listMyGrants,
  type AccessRequest,
  type Grant,
} from '@/api/access';

export interface RequestAccessRow {
  id: string;
  /** Dataset name when the grant has one, otherwise the dataset id. */
  label: string;
  status: string;
  /** Person or system that recorded the decision, when ADS or the grant exposes it. */
  decidedBy: string | null;
  /** ISO timestamp from the matching grant, or from the request if ADS adds one. */
  expiresAt: string | null;
}

type RequestWithDecision = AccessRequest & {
  decided_by?: string;
  decision?: { actor?: string } | string | null;
  expires_at?: string;
};

function sourceLabel(source: string): string {
  switch (source) {
    case 'dac_approval':
      return 'DAC';
    case 'duo_auto_approval':
      return 'Automatic DUO check';
    case 'institutional_mapping':
      return 'Institution';
    default:
      return source;
  }
}

function decisionActor(request: RequestWithDecision): string | null {
  const direct = request.decided_by?.trim();
  if (direct) return direct;
  const decision = request.decision;
  if (decision && typeof decision === 'object') {
    const actor = decision.actor?.trim();
    if (actor) return actor;
  }
  if (typeof decision === 'string' && decision.trim()) return decision.trim();
  return null;
}

function activeGrants(grants: Grant[]): Grant[] {
  return grants.filter((grant) => !grant.revoked_at);
}

function matchGrant(request: AccessRequest, grants: Grant[]): Grant | undefined {
  const active = activeGrants(grants);
  const byRequest = active.find((grant) => grant.request_id && grant.request_id === request.id);
  if (byRequest) return byRequest;
  if (request.status !== 'approved') return undefined;
  return active.find((grant) => grant.dataset_id === request.dataset_id);
}

export function joinRequestsAndGrants(
  requests: AccessRequest[],
  grants: Grant[],
): RequestAccessRow[] {
  return requests.map((request) => {
    const detailed = request as RequestWithDecision;
    const grant = matchGrant(request, grants);
    const label = grant?.dataset_name?.trim() || request.dataset_id;
    return {
      id: request.id,
      label,
      status: request.status,
      decidedBy: decisionActor(detailed) ?? (grant?.source ? sourceLabel(grant.source) : null),
      expiresAt: grant?.expires_at ?? detailed.expires_at ?? null,
    };
  });
}

/** YYYY-MM-DD from an ISO timestamp so the list does not depend on the viewer timezone. */
export function formatExpiresDay(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const day = iso.slice(0, 10);
  return /^\d{4}-\d{2}-\d{2}$/.test(day) ? day : iso;
}

/**
 * Researcher view of ADS requests.
 * `GET /access/v1/access-requests/:id` is the per-request read (it does not
 * include the DAC actor today). `GET /access/v1/me/grants` supplies expiry and,
 * when no actor is present, the grant source as who decided.
 */
export async function loadMyRequestRows(): Promise<RequestAccessRow[]> {
  const [{ requests }, { grants }] = await Promise.all([
    listMyAccessRequests(),
    listMyGrants(),
  ]);
  const details = await Promise.all(
    requests.map(async (row) => {
      try {
        return await getAccessRequest(row.id);
      } catch {
        return row;
      }
    }),
  );
  return joinRequestsAndGrants(details, grants);
}
