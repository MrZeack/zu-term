import { invoke } from '@tauri-apps/api/core';
import type { AgentProvider } from '../workspace/agent.ts';
import type { AgentUsageSnapshot, ClaudeHookStatus } from './agent-usage.ts';

export const agentUsageClient = {
  fetch: (providers: AgentProvider[], force = false) =>
    invoke<Record<string, AgentUsageSnapshot>>('agent_usage_fetch', { providers, force }),
  claudeHookStatus: () => invoke<ClaudeHookStatus>('agent_usage_claude_hook_status'),
  installClaudeHook: () => invoke<ClaudeHookStatus>('agent_usage_install_claude_hook'),
  uninstallClaudeHook: () => invoke<ClaudeHookStatus>('agent_usage_uninstall_claude_hook'),
};
