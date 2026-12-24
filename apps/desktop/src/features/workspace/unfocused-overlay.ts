import { APP_NAME } from '../../core/brand.ts';
import { shortPath } from '../pane-header/pane-title.ts';

export interface UnfocusedWorkspaceInput {
  focused: boolean;
  workspaceName?: string | null | undefined;
  workspaceDirty: boolean;
  paneCount: number;
  activePaneName?: string | undefined;
  activePaneCwd?: string | undefined;
  home?: string | undefined;
  attentionCount?: number | undefined;
}

export interface UnfocusedWorkspaceDisplay {
  visible: boolean;
  kicker: 'WORKSPACE' | 'SIN WORKSPACE';
  title: string;
  subtitle: string;
  dirty: boolean;
  attentionLabel: string | null;
}

function cwdBasename(cwd: string | undefined): string {
  if (!cwd) return '';
  return cwd.split('/').filter(Boolean).pop() ?? '';
}

function formatSplitCount(paneCount: number): string {
  return paneCount === 1 ? '1 split' : `${paneCount} splits`;
}

function formatAttentionLabel(count: number | undefined): string | null {
  if (!count || count <= 0) return null;
  return count === 1 ? '1 split con actividad' : `${count} splits con actividad`;
}

export function buildUnfocusedWorkspaceDisplay(
  input: UnfocusedWorkspaceInput,
): UnfocusedWorkspaceDisplay {
  const workspaceName = input.workspaceName?.trim() ?? '';
  const hasWorkspace = workspaceName.length > 0;
  const fallbackTitle =
    input.activePaneName?.trim() || cwdBasename(input.activePaneCwd) || APP_NAME;
  const shortCwd = shortPath(input.activePaneCwd, input.home, 64);
  const splits = formatSplitCount(input.paneCount);

  return {
    visible: !input.focused,
    kicker: hasWorkspace ? 'WORKSPACE' : 'SIN WORKSPACE',
    title: hasWorkspace ? workspaceName : fallbackTitle,
    subtitle: shortCwd ? `${splits} · ${shortCwd}` : splits,
    dirty: hasWorkspace && input.workspaceDirty,
    attentionLabel: formatAttentionLabel(input.attentionCount),
  };
}
