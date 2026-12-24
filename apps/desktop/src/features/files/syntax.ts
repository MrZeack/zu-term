export type CodeLanguage =
  | 'typescript'
  | 'rust'
  | 'json'
  | 'yaml'
  | 'toml'
  | 'shell'
  | 'css'
  | 'sql'
  | 'python'
  | 'markdown'
  | 'plain';

export type CodeTokenKind = 'plain' | 'comment' | 'string' | 'keyword' | 'number' | 'property';

export interface CodeToken {
  kind: CodeTokenKind;
  text: string;
}

const MARKDOWN_EXT = /\.(?:md|markdown|mdx|mkd)$/i;

export function isMarkdownFile(fileName: string): boolean {
  return MARKDOWN_EXT.test(fileName);
}

export function languageFromFileName(fileName: string): CodeLanguage {
  const lower = fileName.toLowerCase();
  if (isMarkdownFile(lower)) return 'markdown';
  if (lower === 'makefile' || lower === 'dockerfile' || lower.startsWith('.env')) return 'shell';
  const dot = lower.lastIndexOf('.');
  if (dot < 0) return 'plain';
  switch (lower.slice(dot + 1)) {
    case 'ts':
    case 'tsx':
    case 'js':
    case 'jsx':
    case 'mjs':
    case 'cjs':
    case 'vue':
      return 'typescript';
    case 'rs':
      return 'rust';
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
    case 'css':
    case 'scss':
      return 'css';
    case 'sql':
    case 'prisma':
      return 'sql';
    case 'py':
      return 'python';
    default:
      return 'plain';
  }
}

const KEYWORDS: Record<CodeLanguage, Set<string>> = {
  typescript: new Set([
    'import',
    'export',
    'from',
    'const',
    'let',
    'var',
    'function',
    'return',
    'if',
    'else',
    'for',
    'while',
    'switch',
    'case',
    'break',
    'continue',
    'async',
    'await',
    'type',
    'interface',
    'class',
    'extends',
    'new',
    'try',
    'catch',
    'finally',
    'throw',
    'true',
    'false',
    'null',
    'undefined',
  ]),
  rust: new Set([
    'use',
    'mod',
    'pub',
    'fn',
    'let',
    'mut',
    'const',
    'struct',
    'enum',
    'impl',
    'trait',
    'for',
    'in',
    'while',
    'loop',
    'if',
    'else',
    'match',
    'return',
    'async',
    'await',
    'move',
    'ref',
    'where',
    'self',
    'Self',
    'true',
    'false',
    'Some',
    'None',
    'Ok',
    'Err',
  ]),
  json: new Set(['true', 'false', 'null']),
  yaml: new Set(['true', 'false', 'null', 'yes', 'no']),
  toml: new Set(['true', 'false']),
  shell: new Set([
    'if',
    'then',
    'else',
    'elif',
    'fi',
    'for',
    'in',
    'do',
    'done',
    'while',
    'case',
    'esac',
    'export',
    'local',
    'return',
    'exit',
    'set',
    'function',
  ]),
  css: new Set(['import', 'media', 'keyframes', 'from', 'to', 'important']),
  sql: new Set([
    'SELECT',
    'FROM',
    'WHERE',
    'INSERT',
    'INTO',
    'UPDATE',
    'DELETE',
    'CREATE',
    'TABLE',
    'INDEX',
    'ALTER',
    'DROP',
    'JOIN',
    'ON',
    'PRIMARY',
    'KEY',
    'NOT',
    'NULL',
    'UNIQUE',
    'DEFAULT',
    'REFERENCES',
    'CASCADE',
    'model',
    'enum',
    'datasource',
    'generator',
  ]),
  python: new Set([
    'import',
    'from',
    'def',
    'class',
    'return',
    'if',
    'elif',
    'else',
    'for',
    'in',
    'while',
    'with',
    'as',
    'try',
    'except',
    'finally',
    'raise',
    'True',
    'False',
    'None',
    'async',
    'await',
  ]),
  markdown: new Set(),
  plain: new Set(),
};

function commentPrefix(language: CodeLanguage): string | null {
  switch (language) {
    case 'typescript':
    case 'rust':
      return '//';
    case 'yaml':
    case 'toml':
    case 'shell':
    case 'python':
      return '#';
    case 'sql':
      return '--';
    default:
      return null;
  }
}

export function tokenizeCodeLine(line: string, language: CodeLanguage): CodeToken[] {
  if (!line || language === 'plain') {
    return [{ kind: 'plain', text: line }];
  }

  const tokens: CodeToken[] = [];
  const push = (kind: CodeTokenKind, text: string) => {
    if (!text) return;
    const prev = tokens.at(-1);
    if (prev && prev.kind === kind) {
      prev.text += text;
    } else {
      tokens.push({ kind, text });
    }
  };

  const comment = commentPrefix(language);
  const keywords = KEYWORDS[language];
  let i = 0;

  while (i < line.length) {
    const rest = line.slice(i);

    if (comment && rest.startsWith(comment)) {
      push('comment', rest);
      break;
    }

    const ch = line[i] ?? '';
    if (ch === '"' || ch === "'" || (ch === '`' && language === 'typescript')) {
      let j = i + 1;
      while (j < line.length) {
        if (line[j] === '\\') {
          j += 2;
          continue;
        }
        if (line[j] === ch) {
          j += 1;
          break;
        }
        j += 1;
      }
      const literal = line.slice(i, j);
      const after = line.slice(j).trimStart();
      if (language === 'json' && ch === '"' && after.startsWith(':')) {
        push('property', literal);
      } else {
        push('string', literal);
      }
      i = j;
      continue;
    }

    if (/[0-9]/.test(ch) && (i === 0 || !/[A-Za-z0-9_]/.test(line[i - 1] ?? ''))) {
      const numMatch = /^(?:0x[0-9a-fA-F_]+|\d+(?:\.\d+)?)/.exec(rest);
      if (numMatch) {
        push('number', numMatch[0]);
        i += numMatch[0].length;
        continue;
      }
    }

    if (/[A-Za-z_]/.test(ch)) {
      const wordMatch = /^[A-Za-z_][A-Za-z0-9_]*/.exec(rest);
      if (wordMatch) {
        const word = wordMatch[0];
        const after = line.slice(i + word.length);
        if (
          (language === 'yaml' || language === 'toml') &&
          i === line.length - rest.length &&
          /^\s*[:=]/.test(after)
        ) {
          push('property', word);
        } else if (keywords.has(word) || (language === 'sql' && keywords.has(word.toUpperCase()))) {
          push('keyword', word);
        } else {
          push('plain', word);
        }
        i += word.length;
        continue;
      }
    }

    push('plain', ch);
    i += 1;
  }

  return tokens;
}

export function formatFileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  return `${mb.toFixed(1)} MB`;
}
