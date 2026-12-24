import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  AGENT_TURN_EVENT,
  type AgentTurnEvent,
  type TelegramStatus,
  type TurnInput,
} from './telegram.ts';

export const telegramClient = {
  status: () => invoke<TelegramStatus>('telegram_status'),
  configure: (token: string) => invoke<TelegramStatus>('telegram_configure', { token }),
  link: () => invoke<TelegramStatus>('telegram_link'),
  setEnabled: (enabled: boolean) => invoke<TelegramStatus>('telegram_set_enabled', { enabled }),
  forget: () => invoke<TelegramStatus>('telegram_forget'),
  test: () => invoke<string>('telegram_test'),
  notifyTurn: (input: TurnInput) => invoke<boolean>('telegram_notify_turn', { input }),
  onTurn: (handler: (event: AgentTurnEvent) => void) =>
    listen<AgentTurnEvent>(AGENT_TURN_EVENT, (event) => handler(event.payload)),
  installClaudeHook: () => invoke<TelegramStatus>('telegram_install_claude_hook'),
  uninstallClaudeHook: () => invoke<TelegramStatus>('telegram_uninstall_claude_hook'),
  installAntigravityHook: () => invoke<TelegramStatus>('telegram_install_antigravity_hook'),
  uninstallAntigravityHook: () => invoke<TelegramStatus>('telegram_uninstall_antigravity_hook'),
};
