import type { ReactElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { AllowlistedAnalyses } from '@/components/AllowlistedAnalyses';
import { AssistantNavLink } from '@/components/AssistantNavLink';
import { MyRequestsList } from '@/components/MyRequestsList';
import { I18nProvider } from '@/i18n/I18nProvider';
import { toolsForAllowlist } from '@/lib/analysisTools';
import { joinRequestsAndGrants } from '@/lib/myRequests';
import { curatedWorkflowsForImages } from '@/lib/workflows';
import type { AccessRequest, Grant } from '@/api/access';

const DEMO_IMAGES = [
  'docker.io/library/alpine:3.20.3@sha256:1e42bbe2508154c9126d48c2b8a75420c3544343bf86fd041fb7527e017a4b4a',
  'quay.io/biocontainers/bcftools:1.20--h8b25389_0@sha256:badc3a0c7af72a83e5761ab0e881aa84204694bdead003b47552cb283958f78d',
  'quay.io/biocontainers/blast:2.16.0--h66d330f_5@sha256:9dfc69f990c0aeb936276ee591ed32919a79f46dfa34060055e05a050a17959c',
];

function render(node: ReactElement): string {
  return renderToStaticMarkup(<I18nProvider>{node}</I18nProvider>);
}

describe('my requests', () => {
  it('shows an empty state when ADS is not configured', () => {
    const html = render(
      <MyRequestsList adsConfigured={false} signedIn={false} rows={[]} />,
    );
    expect(html).toContain('Access requests are not configured on this installation.');
    expect(html).not.toContain('data-testid="requests-table"');
  });

  it('shows an empty list when the researcher has no requests', () => {
    const html = render(
      <MyRequestsList adsConfigured signedIn rows={[]} />,
    );
    expect(html).toContain('You have not submitted any access requests.');
    expect(html).not.toContain('data-testid="request-row"');
  });

  it('lists request, status, decided by, and expires', () => {
    const html = render(
      <MyRequestsList
        adsConfigured
        signedIn
        rows={[
          {
            id: 'req-1',
            label: 'Synthetic cohort',
            status: 'approved',
            decidedBy: 'DAC',
            expiresAt: '2026-12-31T00:00:00Z',
          },
        ]}
      />,
    );
    expect(html).toContain('Synthetic cohort');
    expect(html).toContain('approved');
    expect(html).toContain('DAC');
    expect(html).toContain('2026-12-31');
    expect(html).toContain('Decided by');
    expect(html).toContain('Expires');
  });

  it('joins grants for expiry and falls back to the grant source when ADS has no actor', () => {
    const requests: AccessRequest[] = [
      {
        id: 'req-1',
        researcher_id: 'researcher',
        dataset_id: 'ds-1',
        project_id: 'proj-1',
        status: 'approved',
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-02T00:00:00Z',
      },
      {
        id: 'req-2',
        researcher_id: 'researcher',
        dataset_id: 'ds-2',
        project_id: 'proj-1',
        status: 'pending',
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      },
    ];
    const grants: Grant[] = [
      {
        id: 'grant-1',
        researcher_id: 'researcher',
        dataset_id: 'ds-1',
        duo_codes: [],
        created_at: '2026-01-02T00:00:00Z',
        source: 'duo_auto_approval',
        expires_at: '2026-06-01T00:00:00Z',
        request_id: 'req-1',
        dataset_name: 'Demo set',
      },
      {
        id: 'grant-revoked',
        researcher_id: 'researcher',
        dataset_id: 'ds-2',
        duo_codes: [],
        created_at: '2026-01-01T00:00:00Z',
        source: 'dac_approval',
        revoked_at: '2026-02-01T00:00:00Z',
      },
    ];
    const rows = joinRequestsAndGrants(requests, grants);
    expect(rows[0]).toMatchObject({
      label: 'Demo set',
      status: 'approved',
      decidedBy: 'Automatic DUO check',
      expiresAt: '2026-06-01T00:00:00Z',
    });
    expect(rows[1]).toMatchObject({
      label: 'ds-2',
      status: 'pending',
      decidedBy: null,
      expiresAt: null,
    });
  });
});

describe('assistant link', () => {
  it('is hidden when the URL is empty', () => {
    expect(render(<AssistantNavLink url="" />)).toBe('');
    expect(render(<AssistantNavLink url="   " />)).toBe('');
    expect(render(<AssistantNavLink url="javascript:alert(1)" />)).toBe('');
  });

  it('is shown when an assistant URL is configured', () => {
    const html = render(<AssistantNavLink url="https://assistant.example/chat" />);
    expect(html).toContain('href="https://assistant.example/chat"');
    expect(html).toContain('Assistant');
    expect(html).toContain('target="_blank"');
    expect(html).toContain('rel="noopener noreferrer"');
  });
});

describe('allow-listed analyses', () => {
  it('renders only the configured tools', () => {
    const tools = toolsForAllowlist(DEMO_IMAGES);
    expect(tools.map((offer) => offer.tool.id)).toEqual(['alpine', 'bcftools', 'blastn']);
    const html = render(<AllowlistedAnalyses tools={tools} onRun={() => undefined} />);
    expect(html).toContain('alpine');
    expect(html).toContain('bcftools');
    expect(html).toContain('blastn');
    expect(html).toContain('Run alpine');
    expect(html).toContain('Run bcftools');
    expect(html).toContain('Run blastn');
    expect(html).not.toContain('GATK');
    expect(html).not.toContain('Tiny Germline');
    expect(html).toContain(DEMO_IMAGES[2]);
  });

  it('does not show GATK or Tiny Germline unless those images are configured', () => {
    expect(toolsForAllowlist([]).map((offer) => offer.tool.id)).toEqual([]);
    expect(toolsForAllowlist(undefined)).toEqual([]);
    const gatkOnly = toolsForAllowlist([
      'quay.io/biocontainers/gatk:4.5.0.0--py310hdfd78af_0@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    ]);
    expect(gatkOnly.map((offer) => offer.tool.id)).toEqual(['gatk']);
    const html = render(<AllowlistedAnalyses tools={gatkOnly} onRun={() => undefined} />);
    expect(html).toContain('GATK');
    expect(html).not.toContain('Tiny Germline');
    expect(html).not.toContain('>alpine<');
  });

  it('keeps curated workflows when no allow-list is set, and hides Tiny Germline when it is not listed', () => {
    const open = curatedWorkflowsForImages(undefined);
    expect(open.some((workflow) => workflow.id === 'tiny-germline-hc')).toBe(true);
    const demo = curatedWorkflowsForImages(DEMO_IMAGES);
    expect(demo.some((workflow) => workflow.id === 'tiny-germline-hc')).toBe(false);
    expect(demo).toEqual([]);
    const pinned = curatedWorkflowsForImages([
      'ghcr.io/example/tiny-germline:1@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
    ]);
    expect(pinned.map((workflow) => workflow.id)).toEqual(['tiny-germline-hc']);
  });
});
