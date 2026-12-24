// Telegram notices when an agent finishes its turn. The bot token never comes
// back from the backend; the window only sends where the turn happened.
import type { AgentProvider, AgentState } from '../workspace/agent.ts';

export interface TelegramStatus {
  configured: boolean;
  bot: string | null;
  linked: boolean;
  chatName: string | null;
  enabled: boolean;
  claudeHook: boolean;
  antigravityHook: boolean;
  loadError: string | null;
}

export const DEFAULT_TELEGRAM_STATUS: TelegramStatus = {
  configured: false,
  bot: null,
  linked: false,
  chatName: null,
  enabled: false,
  claudeHook: false,
  antigravityHook: false,
  loadError: null,
};

export const AGENT_TURN_EVENT = 'zu-term://agent-turn';

export interface AgentTurnEvent {
  ptyId: number;
  agent: AgentProvider;
}

export function paneIdForPty(ptyIds: Record<string, number>, ptyId: number): string | undefined {
  return Object.keys(ptyIds).find((id) => ptyIds[id] === ptyId);
}

export interface TurnInput {
  agent: AgentProvider;
  paneKey: string;
  workspace: string | null;
  place: string;
}

interface TurnPane {
  name?: string | undefined;
  cwd?: string | undefined;
  terminalTitle?: string | undefined;
  agent?: AgentState | undefined;
}

function folderName(cwd: string | undefined): string {
  return cwd?.split('/').filter(Boolean).pop() ?? '';
}

/// The notice for a turn that ended, only if that agent runs in the pane.
/// The terminal title is left out: agents put the conversation topic there.
export function turnInput(
  paneId: string,
  pane: TurnPane,
  workspace: string | null | undefined,
  provider: AgentProvider,
): TurnInput | undefined {
  if (pane.agent?.provider !== provider) return undefined;
  const place = pane.name?.trim() || folderName(pane.cwd) || 'shell';
  return { agent: provider, paneKey: paneId, workspace: workspace?.trim() || null, place };
}

export interface TelegramIndicator {
  tone: 'muted' | 'warning' | 'ok';
  label: string;
  tooltip: string;
}

export function telegramIndicator(status: TelegramStatus): TelegramIndicator {
  if (status.loadError) {
    return {
      tone: 'warning',
      label: 'TELEGRAM',
      tooltip: `Configuración dañada: ${status.loadError}`,
    };
  }
  if (!status.configured || !status.linked) {
    return {
      tone: 'muted',
      label: 'TELEGRAM',
      tooltip: status.configured
        ? 'Falta vincular tu chat con el bot. Clic para terminar.'
        : 'Recibir un mensaje de Telegram cuando un agente termine su turno.',
    };
  }
  if (!status.enabled) {
    return {
      tone: 'muted',
      label: 'TELEGRAM · apagado',
      tooltip: 'Los avisos están apagados. Clic para editar.',
    };
  }
  if (!status.claudeHook && !status.antigravityHook) {
    return {
      tone: 'warning',
      label: 'TELEGRAM',
      tooltip: 'Activa al menos un hook de agente para que avise al terminar cada turno.',
    };
  }
  return {
    tone: 'ok',
    label: 'TELEGRAM',
    tooltip: `Avisos a ${status.chatName ?? 'tu chat'} por @${status.bot ?? 'bot'}.`,
  };
}
