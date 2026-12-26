import type { AgentUsageSnapshot } from '../agent-usage/agent-usage.ts';
import type { GitDirectoryInfo } from '../git/git.ts';
import type { PaneState } from '../layout/layout.store.ts';
import { paneTitle } from '../pane-header/pane-title.ts';

export type RemoteConnectionState = 'disconnected' | 'connecting' | 'connected';

export interface RemoteStatus {
  state: RemoteConnectionState;
  serverUrl: string;
  hasToken: boolean;
  enabled: boolean;
  keepAwake: boolean;
  viewers: number;
  fingerprint: string;
  lastError: string | null;
  // Phones waiting for approval and approved phones, by fingerprint.
  pendingClients: string[];
  authorizedClients: string[];
}

export interface RemotePaneSummary {
  paneId: string;
  ptyId: number;
  title: string;
  cwd?: string;
  branch?: string;
  command?: string;
  agent?: {
    provider: 'codex' | 'claude' | 'kiro' | 'muse' | 'antigravity';
    sessionId?: string;
    usage?: AgentUsageSnapshot;
  };
  cols?: number;
  rows?: number;
  attention?: {
    kind: 'done' | 'bell' | 'notification';
    message?: string;
  };
}

export interface RemoteWindowSummary {
  windowId: string;
  workspaceId: string | null;
  workspaceName: string | null;
  activePaneId: string;
  panes: RemotePaneSummary[];
}

export const DEFAULT_REMOTE_STATUS: RemoteStatus = {
  state: 'disconnected',
  serverUrl: '',
  hasToken: false,
  enabled: false,
  keepAwake: false,
  viewers: 0,
  fingerprint: '',
  lastError: null,
  pendingClients: [],
  authorizedClients: [],
};

export interface BuildRemoteWindowInput {
  windowId: string;
  workspaceId: string | null;
  workspaceName: string | null;
  activePaneId: string;
  panes: Record<string, PaneState>;
  ptyIds: Record<string, number>;
  terminalSizes: Record<string, { cols: number; rows: number }>;
  gitBranches: Record<string, GitDirectoryInfo>;
  agentUsage?: Record<string, AgentUsageSnapshot>;
  paneAgentUsage?: Record<string, AgentUsageSnapshot>;
}

export function buildRemoteWindowSummary(input: BuildRemoteWindowInput): RemoteWindowSummary {
  const panes: RemotePaneSummary[] = [];
  for (const [paneId, pane] of Object.entries(input.panes)) {
    const ptyId = input.ptyIds[paneId];
    if (ptyId === undefined) continue;
    const cwd = pane.cwd ?? pane.startCwd;
    const branch = cwd ? input.gitBranches[cwd]?.branch : undefined;
    const size = input.terminalSizes[paneId];
    const usage = pane.agent
      ? (input.paneAgentUsage?.[paneId] ?? input.agentUsage?.[pane.agent.provider])
      : undefined;
    panes.push({
      paneId,
      ptyId,
      title: paneTitle(pane),
      ...(cwd ? { cwd } : {}),
      ...(branch ? { branch } : {}),
      ...(pane.command ? { command: pane.command } : {}),
      ...(pane.agent
        ? {
            agent: {
              provider: pane.agent.provider,
              ...(pane.agent.sessionId ? { sessionId: pane.agent.sessionId } : {}),
              ...(usage ? { usage } : {}),
            },
          }
        : {}),
      ...(size ? { cols: size.cols, rows: size.rows } : {}),
      ...(pane.attention
        ? {
            attention: {
              kind: pane.attention.kind,
              ...(pane.attention.message ? { message: pane.attention.message } : {}),
            },
          }
        : {}),
    });
  }
  return {
    windowId: input.windowId,
    workspaceId: input.workspaceId,
    workspaceName: input.workspaceName,
    activePaneId: input.activePaneId,
    panes,
  };
}

export function sameRemoteWindowSummary(
  a: RemoteWindowSummary | null,
  b: RemoteWindowSummary,
): boolean {
  if (!a) return false;
  return JSON.stringify(a) === JSON.stringify(b);
}

export function remoteToolbarLabel(status: RemoteStatus): string {
  if (status.pendingClients.length > 0) {
    return `Remoto · aprobar ${status.pendingClients.length}`;
  }
  if (status.state === 'connected') {
    return status.viewers > 0 ? `Remoto · ${status.viewers}` : 'Remoto';
  }
  if (status.state === 'connecting') {
    return 'Conectando…';
  }
  return 'Remoto';
}

/** How long the confirm button of a phone approval stays inert, so a click
 * meant for something else (a dialog that just opened, a double click, a row
 * that moved) never approves a key. */
export const APPROVAL_ARM_MS = 800;

/** A phone approval in progress: the fingerprint is frozen when chosen. */
export interface PendingApproval {
  fingerprint: string;
  armedAt: number;
}

export function startApproval(fingerprint: string, now: number): PendingApproval {
  return { fingerprint, armedAt: now + APPROVAL_ARM_MS };
}

export function canConfirmApproval(
  approval: PendingApproval | null,
  pendingClients: readonly string[],
  now: number,
): boolean {
  return (
    approval !== null && now >= approval.armedAt && pendingClients.includes(approval.fingerprint)
  );
}
