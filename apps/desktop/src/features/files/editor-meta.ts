import { isMarkdownFile } from './syntax.ts';

export type EditorLanguageId =
  | 'typescript'
  | 'tsx'
  | 'javascript'
  | 'jsx'
  | 'vue'
  | 'html'
  | 'css'
  | 'json'
  | 'yaml'
  | 'toml'
  | 'shell'
  | 'dockerfile'
  | 'sql'
  | 'python'
  | 'rust'
  | 'markdown'
  | 'plain';

export interface EditorCursorInfo {
  line: number;
  col: number;
  selectedChars: number;
  selections: number;
}

export interface EditorTargetLocation {
  line: number;
  endLine?: number | undefined;
  column?: number | undefined;
}

const SHELL_DOTFILES = new Set(['.zshrc', '.zshenv', '.bashrc', '.zprofile', '.gitignore']);

const LANGUAGE_LABELS: Record<EditorLanguageId, string> = {
  typescript: 'TypeScript',
  tsx: 'TSX',
  javascript: 'JavaScript',
  jsx: 'JSX',
  vue: 'Vue',
  html: 'HTML',
  css: 'CSS',
  json: 'JSON',
  yaml: 'YAML',
  toml: 'TOML',
  shell: 'Shell',
  dockerfile: 'Dockerfile',
  sql: 'SQL',
  python: 'Python',
  rust: 'Rust',
  markdown: 'Markdown',
  plain: 'Texto',
};

export function editorLanguageFromFileName(fileName: string): EditorLanguageId {
  const lower = fileName.toLowerCase();
  if (isMarkdownFile(lower)) return 'markdown';
  if (lower === 'dockerfile' || lower.startsWith('dockerfile.')) return 'dockerfile';
  if (lower === 'makefile' || lower.startsWith('.env') || SHELL_DOTFILES.has(lower)) {
    return 'shell';
  }
  const dot = lower.lastIndexOf('.');
  if (dot < 0) return 'plain';
  switch (lower.slice(dot + 1)) {
    case 'ts':
    case 'mts':
    case 'cts':
      return 'typescript';
    case 'tsx':
      return 'tsx';
    case 'js':
    case 'mjs':
    case 'cjs':
      return 'javascript';
    case 'jsx':
      return 'jsx';
    case 'vue':
      return 'vue';
    case 'html':
    case 'htm':
    case 'svg':
    case 'xml':
      return 'html';
    case 'css':
    case 'scss':
      return 'css';
    case 'json':
    case 'jsonc':
      return 'json';
    case 'yml':
    case 'yaml':
      return 'yaml';
    case 'toml':
      return 'toml';
    case 'sh':
    case 'bash':
    case 'zsh':
    case 'fish':
      return 'shell';
    case 'sql':
    case 'prisma':
      return 'sql';
    case 'py':
      return 'python';
    case 'rs':
      return 'rust';
    default:
      return 'plain';
  }
}

export function editorLanguageLabel(lang: EditorLanguageId): string {
  return LANGUAGE_LABELS[lang];
}

export function detectLineEnding(text: string): 'CRLF' | 'LF' {
  return text.includes('\r\n') ? 'CRLF' : 'LF';
}

export function formatCursorStatus(cursor: EditorCursorInfo): string {
  let label = `Ln ${cursor.line}, Col ${cursor.col}`;
  if (cursor.selectedChars > 0) {
    label += ` (${cursor.selectedChars} sel)`;
  }
  if (cursor.selections > 1) {
    label += ` · ${cursor.selections} cursores`;
  }
  return label;
}
