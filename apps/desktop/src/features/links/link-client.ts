import { invoke } from '@tauri-apps/api/core';

export interface TerminalLinkEditorTarget {
  kind: 'editor';
  path: string;
  line: number | null;
  endLine: number | null;
  column: number | null;
}

export type TerminalLinkResult =
  { kind: 'ignored' } | { kind: 'external' } | TerminalLinkEditorTarget;

// `open` hands the target to the system launcher; `openFromTerminal` routes
// editable UTF-8 text files (≤ 1 MiB) back to the built-in editor.
export const linkClient = {
  open: (target: string, cwd: string | undefined) =>
    invoke<boolean>('open_link', { target, cwd: cwd ?? null }),
  openFromTerminal: (target: string, cwd: string | undefined) =>
    invoke<TerminalLinkResult>('open_terminal_link', { target, cwd: cwd ?? null }),
};
