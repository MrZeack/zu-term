export type MarkdownInline =
  | { kind: 'text'; text: string }
  | { kind: 'strong'; text: string }
  | { kind: 'em'; text: string }
  | { kind: 'del'; text: string }
  | { kind: 'code'; text: string }
  | { kind: 'link'; label: string; href: string };

export interface MarkdownListItem {
  checked: boolean | null;
  inlines: MarkdownInline[];
  children: MarkdownListItem[];
}

export type MarkdownAlertKind = 'note' | 'tip' | 'important' | 'warning' | 'caution';
export type TableAlign = 'left' | 'center' | 'right' | null;

export type MarkdownBlock =
  | { kind: 'heading'; level: 1 | 2 | 3 | 4 | 5 | 6; inlines: MarkdownInline[] }
  | { kind: 'paragraph'; inlines: MarkdownInline[] }
  | { kind: 'code'; language: string; code: string }
  | { kind: 'blockquote'; alert: MarkdownAlertKind | null; paragraphs: MarkdownInline[][] }
  | { kind: 'list'; ordered: boolean; items: MarkdownListItem[] }
  | {
      kind: 'table';
      headers: MarkdownInline[][];
      alignments: TableAlign[];
      rows: MarkdownInline[][][];
    }
  | { kind: 'hr' };

export type ResolvedHref = { kind: 'external'; url: string } | { kind: 'file'; path: string };

const SAFE_EXTERNAL_PREFIX = /^https?:\/\/\S+$/i;
const UNSAFE_SCHEME = /^[a-z][a-z0-9+.-]*:/i;

function isSafeHref(href: string): boolean {
  const trimmed = href.trim();
  if (!trimmed) return false;
  if (SAFE_EXTERNAL_PREFIX.test(trimmed)) return true;
  if (trimmed.startsWith('#')) return true;
  return !UNSAFE_SCHEME.test(trimmed);
}

export function resolveMarkdownHref(href: string, currentFilePath: string): ResolvedHref | null {
  const trimmed = href.trim();
  if (!trimmed || trimmed.startsWith('#')) return null;
  if (SAFE_EXTERNAL_PREFIX.test(trimmed)) {
    return { kind: 'external', url: trimmed };
  }
  if (UNSAFE_SCHEME.test(trimmed)) return null;

  const clean = trimmed.split('#')[0]?.split('?')[0] ?? '';
  if (!clean) return null;

  const baseDir = currentFilePath.includes('/')
    ? currentFilePath.slice(0, currentFilePath.lastIndexOf('/')) || '/'
    : '/';
  const rawSegments = (clean.startsWith('/') ? clean : `${baseDir}/${clean}`).split('/');
  const normalized: string[] = [];
  for (const segment of rawSegments) {
    if (!segment || segment === '.') continue;
    if (segment === '..') {
      normalized.pop();
    } else {
      normalized.push(segment);
    }
  }
  return { kind: 'file', path: `/${normalized.join('/')}` };
}

export function parseInline(text: string): MarkdownInline[] {
  const nodes: MarkdownInline[] = [];
  let cursor = 0;

  const pushText = (chunk: string) => {
    if (!chunk) return;
    const prev = nodes.at(-1);
    if (prev && prev.kind === 'text') {
      prev.text += chunk;
    } else {
      nodes.push({ kind: 'text', text: chunk });
    }
  };

  while (cursor < text.length) {
    const rest = text.slice(cursor);

    // Inline code: `code`
    if (rest.startsWith('`')) {
      const end = rest.indexOf('`', 1);
      if (end > 1) {
        nodes.push({ kind: 'code', text: rest.slice(1, end) });
        cursor += end + 1;
        continue;
      }
    }

    // DEFERRED(D-2)
    // Markdown link: [label](href)
    if (rest.startsWith('[')) {
      const linkMatch = /^\[([^\]\n]+)\]\(([^)\n]+)\)/.exec(rest);
      if (linkMatch) {
        const label = linkMatch[1] ?? '';
        const href = (linkMatch[2] ?? '').trim();
        if (isSafeHref(href)) {
          nodes.push({ kind: 'link', label, href });
        } else {
          pushText(label);
        }
        cursor += linkMatch[0].length;
        continue;
      }
    }

    // Strong: **text** or __text__
    const strongMatch = /^(?:\*\*([^*\n]+)\*\*|__([^_\n]+)__)/.exec(rest);
    if (strongMatch) {
      nodes.push({ kind: 'strong', text: strongMatch[1] ?? strongMatch[2] ?? '' });
      cursor += strongMatch[0].length;
      continue;
    }

    // Strikethrough: ~~text~~
    const delMatch = /^~~([^~\n]+)~~/.exec(rest);
    if (delMatch) {
      nodes.push({ kind: 'del', text: delMatch[1] ?? '' });
      cursor += delMatch[0].length;
      continue;
    }

    // Emphasis: *text* or _text_ (not mid-identifier for _)
    const emStar = /^\*([^*\n]+)\*/.exec(rest);
    if (emStar) {
      nodes.push({ kind: 'em', text: emStar[1] ?? '' });
      cursor += emStar[0].length;
      continue;
    }
    if (rest.startsWith('_') && (cursor === 0 || !/[A-Za-z0-9]/.test(text[cursor - 1] ?? ''))) {
      const emUnder = /^_([^_\n]+)_(?![A-Za-z0-9])/.exec(rest);
      if (emUnder) {
        nodes.push({ kind: 'em', text: emUnder[1] ?? '' });
        cursor += emUnder[0].length;
        continue;
      }
    }

    // Bare URL autolink: https://... or http://...
    const urlMatch = /^https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"`]/.exec(rest);
    if (urlMatch) {
      nodes.push({ kind: 'link', label: urlMatch[0], href: urlMatch[0] });
      cursor += urlMatch[0].length;
      continue;
    }

    pushText(text[cursor] ?? '');
    cursor += 1;
  }

  return nodes;
}

function splitTableRow(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, '').replace(/\|$/, '');
  return trimmed.split('|').map((cell) => cell.trim());
}

function parseTableSeparator(line: string): TableAlign[] | null {
  if (!line.includes('|')) return null;
  const cells = splitTableRow(line);
  if (cells.length === 0) return null;
  const aligns: TableAlign[] = [];
  for (const cell of cells) {
    if (!/^:?-{3,}:?$/.test(cell)) return null;
    if (cell.startsWith(':') && cell.endsWith(':')) aligns.push('center');
    else if (cell.endsWith(':')) aligns.push('right');
    else if (cell.startsWith(':')) aligns.push('left');
    else aligns.push(null);
  }
  return aligns;
}

const LIST_LINE_RE = /^(\s*)([-*+]|\d+\.)\s+(.*)$/;
const TASK_PREFIX_RE = /^\[( |x|X)\]\s+(.*)$/;
const ALERT_LINE_RE = /^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*$/i;

function isBlockStart(line: string, nextLine: string | undefined): boolean {
  const trimmed = line.trim();
  if (!trimmed) return true;
  if (/^#{1,6}\s+/.test(trimmed)) return true;
  if (/^(```|~~~)/.test(trimmed)) return true;
  if (/^>\s?/.test(trimmed)) return true;
  if (/^(?:[-*_]\s*){3,}$/.test(trimmed)) return true;
  if (LIST_LINE_RE.test(line)) return true;
  if (trimmed.includes('|') && nextLine !== undefined && parseTableSeparator(nextLine) !== null) {
    return true;
  }
  return false;
}

export function parseMarkdown(source: string): MarkdownBlock[] {
  const lines = source.replace(/\r\n?/g, '\n').split('\n');
  const blocks: MarkdownBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i] ?? '';
    const trimmed = line.trim();

    if (!trimmed) {
      i += 1;
      continue;
    }

    // Fenced code block
    const fenceMatch = /^(```|~~~)(.*)$/.exec(trimmed);
    if (fenceMatch) {
      const fence = fenceMatch[1] ?? '```';
      const language = (fenceMatch[2] ?? '').trim().split(/\s+/)[0] ?? '';
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !(lines[i] ?? '').trim().startsWith(fence)) {
        codeLines.push(lines[i] ?? '');
        i += 1;
      }
      if (i < lines.length) i += 1;
      blocks.push({ kind: 'code', language, code: codeLines.join('\n') });
      continue;
    }

    // Horizontal rule
    if (/^(?:[-*_]\s*){3,}$/.test(trimmed)) {
      blocks.push({ kind: 'hr' });
      i += 1;
      continue;
    }

    // Heading
    const headingMatch = /^(#{1,6})\s+(.+?)\s*#*$/.exec(trimmed);
    if (headingMatch) {
      const level = Math.min(6, Math.max(1, (headingMatch[1] ?? '#').length)) as
        1 | 2 | 3 | 4 | 5 | 6;
      blocks.push({ kind: 'heading', level, inlines: parseInline(headingMatch[2] ?? '') });
      i += 1;
      continue;
    }

    // Blockquote / GitHub Alert
    if (/^>\s?/.test(trimmed)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^>\s?/.test((lines[i] ?? '').trim())) {
        quoteLines.push((lines[i] ?? '').trim().replace(/^>\s?/, ''));
        i += 1;
      }
      let alert: MarkdownAlertKind | null = null;
      const firstAlert = ALERT_LINE_RE.exec(quoteLines[0]?.trim() ?? '');
      if (firstAlert) {
        alert = (firstAlert[1] ?? 'note').toLowerCase() as MarkdownAlertKind;
        quoteLines.shift();
      }
      const paragraphs: MarkdownInline[][] = [];
      let buf: string[] = [];
      for (const ql of quoteLines) {
        if (!ql.trim()) {
          if (buf.length) {
            paragraphs.push(parseInline(buf.join(' ')));
            buf = [];
          }
        } else {
          buf.push(ql);
        }
      }
      if (buf.length) paragraphs.push(parseInline(buf.join(' ')));
      blocks.push({ kind: 'blockquote', alert, paragraphs });
      continue;
    }

    // GFM Table
    if (trimmed.includes('|') && i + 1 < lines.length) {
      const alignments = parseTableSeparator(lines[i + 1] ?? '');
      if (alignments) {
        const headers = splitTableRow(trimmed).map((cell) => parseInline(cell));
        i += 2;
        const rows: MarkdownInline[][][] = [];
        while (i < lines.length) {
          const rowLine = (lines[i] ?? '').trim();
          if (!rowLine || !rowLine.includes('|')) break;
          rows.push(splitTableRow(rowLine).map((cell) => parseInline(cell)));
          i += 1;
        }
        blocks.push({ kind: 'table', headers, alignments, rows });
        continue;
      }
    }

    // List (supports one level of nested child items for task lists & outlines)
    const listStart = LIST_LINE_RE.exec(line);
    if (listStart) {
      const baseIndent = (listStart[1] ?? '').length;
      const ordered = /\d+\./.test(listStart[2] ?? '');
      const items: MarkdownListItem[] = [];

      while (i < lines.length) {
        const cur = lines[i] ?? '';
        const match = LIST_LINE_RE.exec(cur);
        if (!match) break;
        const indent = (match[1] ?? '').length;
        const isOrdered = /\d+\./.test(match[2] ?? '');
        if (indent <= baseIndent && isOrdered !== ordered) break;

        let content = match[3] ?? '';
        let checked: boolean | null = null;
        const taskMatch = TASK_PREFIX_RE.exec(content);
        if (taskMatch) {
          checked = (taskMatch[1] ?? '').toLowerCase() === 'x';
          content = taskMatch[2] ?? '';
        }

        const item: MarkdownListItem = {
          checked,
          inlines: parseInline(content),
          children: [],
        };

        if (indent > baseIndent && items.length > 0) {
          items.at(-1)?.children.push(item);
        } else {
          items.push(item);
        }
        i += 1;
      }

      blocks.push({ kind: 'list', ordered, items });
      continue;
    }

    // Paragraph
    const paraLines: string[] = [trimmed];
    i += 1;
    while (i < lines.length && !isBlockStart(lines[i] ?? '', lines[i + 1])) {
      paraLines.push((lines[i] ?? '').trim());
      i += 1;
    }
    blocks.push({ kind: 'paragraph', inlines: parseInline(paraLines.join(' ')) });
  }

  return blocks;
}
