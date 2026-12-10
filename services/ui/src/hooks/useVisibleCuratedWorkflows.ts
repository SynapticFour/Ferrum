import { useEffect, useMemo } from 'react';
import { useAdminConfig } from '@/hooks/useAdminConfig';
import { curatedWorkflowsForImages, type CuratedWorkflow } from '@/lib/workflows';

/**
 * When `compute.tes_allowed_images` is non-empty, curated workflows whose
 * containers are not on that list (including Tiny Germline) are omitted.
 * An unset list keeps the full curated catalogue for unrestricted installs.
 */
export function useVisibleCuratedWorkflows(): {
  workflows: CuratedWorkflow[];
  restricted: boolean;
} {
  const { data, isSuccess } = useAdminConfig();
  const images = data?.compute?.tes_allowed_images;
  const restricted = Boolean(isSuccess && images && images.length > 0);
  const workflows = useMemo(
    () => curatedWorkflowsForImages(restricted ? images : undefined),
    [restricted, images],
  );
  return { workflows, restricted };
}

export function curatedSubmitBlocked(
  restricted: boolean,
  workflows: readonly CuratedWorkflow[],
  curatedId: string,
): boolean {
  return restricted && !workflows.some((workflow) => workflow.id === curatedId);
}

/** Drop a default curated workflow (Tiny Germline) once an allow-list hides it. */
export function useGuardCuratedSelection(args: {
  sourceIsCurated: boolean;
  curatedId: string;
  setCuratedId: (id: string) => void;
  setWorkflowUrl: (url: string) => void;
  setWorkflowType?: (workflowType: string) => void;
}): { workflows: CuratedWorkflow[]; restricted: boolean } {
  const visible = useVisibleCuratedWorkflows();
  const { workflows, restricted } = visible;
  const { sourceIsCurated, curatedId, setCuratedId, setWorkflowUrl, setWorkflowType } = args;

  useEffect(() => {
    if (!restricted || !sourceIsCurated) return;
    if (workflows.some((workflow) => workflow.id === curatedId)) return;
    const next = workflows[0];
    if (next) {
      setCuratedId(next.id);
      setWorkflowUrl(next.workflowUrl);
      setWorkflowType?.(next.workflowType);
      return;
    }
    if (curatedId) setCuratedId('');
    setWorkflowUrl('');
  }, [
    restricted,
    workflows,
    sourceIsCurated,
    curatedId,
    setCuratedId,
    setWorkflowUrl,
    setWorkflowType,
  ]);

  return visible;
}
