import { apiPost } from '@/api/client';

/**
 * Analyses the workflow page may offer.
 *
 * The operator allow-list is `FERRUM_TES_ALLOWED_IMAGES`, published on
 * `GET /admin/config` as `compute.tes_allowed_images`. It is not a Passport visa.
 * An empty or missing list means this deployment does not restrict images, so
 * the page does not invent a demo catalogue and the existing curated workflows
 * stay available.
 *
 * Submit path: `POST /ga4gh/tes/v1/tasks` with the exact configured image ref
 * and the fixed argv on the tool. Docker TES calls `ensure_image_allowed` and
 * refuses any other image. This does not submit a WES workflow: those launch
 * Cromwell, Nextflow, Snakemake, or GATK images that are not on the public
 * demo allow-list.
 */
export interface AnalysisTool {
  id: string;
  nameKey: string;
  descriptionKey: string;
  /** Substrings matched against the configured image ref (case-insensitive). */
  imageHints: readonly string[];
  entrypoint: string[];
  command: string[];
}

export interface AnalysisToolOffer {
  tool: AnalysisTool;
  /** The allow-list entry that matched, sent unchanged on the TES task. */
  image: string;
}

export const ANALYSIS_TOOLS: readonly AnalysisTool[] = [
  {
    id: 'alpine',
    nameKey: 'workflows.tools.alpine',
    descriptionKey: 'workflows.tools.alpineDesc',
    imageHints: ['alpine'],
    entrypoint: ['/usr/bin/sha256sum'],
    command: ['/etc/os-release'],
  },
  {
    id: 'bcftools',
    nameKey: 'workflows.tools.bcftools',
    descriptionKey: 'workflows.tools.bcftoolsDesc',
    imageHints: ['bcftools'],
    entrypoint: ['bcftools'],
    command: ['--version'],
  },
  {
    id: 'blastn',
    nameKey: 'workflows.tools.blastn',
    descriptionKey: 'workflows.tools.blastnDesc',
    imageHints: ['/blast:', '/blast@', 'biocontainers/blast'],
    entrypoint: ['blastn'],
    command: ['-version'],
  },
  {
    id: 'gatk',
    nameKey: 'workflows.tools.gatk',
    descriptionKey: 'workflows.tools.gatkDesc',
    imageHints: ['gatk'],
    entrypoint: ['gatk'],
    command: ['--version'],
  },
  {
    id: 'tiny-germline',
    nameKey: 'workflows.tools.tinyGermline',
    descriptionKey: 'workflows.tools.tinyGermlineDesc',
    // A GATK image must not surface Tiny Germline. Match the workflow image name only.
    imageHints: ['tiny-germline', 'tiny_germline', 'haplotypecaller'],
    entrypoint: ['gatk'],
    command: ['--version'],
  },
];

export function imageMatches(image: string, hints: readonly string[]): boolean {
  const hay = image.toLowerCase();
  return hints.some((hint) => hay.includes(hint.toLowerCase()));
}

/** Tools whose image is on the configured allow-list, in catalogue order. */
export function toolsForAllowlist(
  images: readonly string[] | undefined | null,
): AnalysisToolOffer[] {
  if (!images || images.length === 0) return [];
  const offers: AnalysisToolOffer[] = [];
  for (const tool of ANALYSIS_TOOLS) {
    const image = images.find((candidate) => imageMatches(candidate, tool.imageHints));
    if (image) offers.push({ tool, image });
  }
  return offers;
}

export function submitAllowlistedTask(
  tool: AnalysisTool,
  image: string,
): Promise<{ id: string }> {
  return apiPost<{ id: string }>('/ga4gh/tes/v1/tasks', {
    name: tool.id,
    description: `Allow-listed analysis ${tool.id}`,
    executors: [
      {
        image,
        command: tool.command,
        entrypoint: tool.entrypoint,
      },
    ],
    tags: { ferrum_analysis: tool.id },
  });
}
