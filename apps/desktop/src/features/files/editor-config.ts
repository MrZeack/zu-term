import { closeBrackets, closeBracketsKeymap } from '@codemirror/autocomplete';
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { css } from '@codemirror/lang-css';
import { html } from '@codemirror/lang-html';
import { javascript } from '@codemirror/lang-javascript';
import { json } from '@codemirror/lang-json';
import { markdown } from '@codemirror/lang-markdown';
import { python } from '@codemirror/lang-python';
import { rust } from '@codemirror/lang-rust';
import { sql } from '@codemirror/lang-sql';
import { vue } from '@codemirror/lang-vue';
import { yaml } from '@codemirror/lang-yaml';
import {
  bracketMatching,
  foldGutter,
  foldKeymap,
  HighlightStyle,
  indentOnInput,
  indentUnit,
  StreamLanguage,
  syntaxHighlighting,
} from '@codemirror/language';
import { dockerFile } from '@codemirror/legacy-modes/mode/dockerfile';
import { shell } from '@codemirror/legacy-modes/mode/shell';
import { toml } from '@codemirror/legacy-modes/mode/toml';
import {
  highlightSelectionMatches,
  openSearchPanel,
  search,
  searchKeymap,
} from '@codemirror/search';
import { EditorState, type Extension } from '@codemirror/state';
import {
  crosshairCursor,
  drawSelection,
  dropCursor,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
  type KeyBinding,
} from '@codemirror/view';
import { tags as t } from '@lezer/highlight';
import type { EditorCursorInfo, EditorLanguageId, EditorTargetLocation } from './editor-meta.ts';

export {
  detectLineEnding,
  editorLanguageFromFileName,
  editorLanguageLabel,
  formatCursorStatus,
} from './editor-meta.ts';
export type { EditorCursorInfo, EditorLanguageId, EditorTargetLocation } from './editor-meta.ts';

export const CODEMIRROR_ES_PHRASES: Record<string, string> = {
  Find: 'Buscar',
  Replace: 'Reemplazar',
  next: 'siguiente',
  previous: 'anterior',
  all: 'todo',
  'match case': 'mayús./minús.',
  'by word': 'palabra completa',
  regexp: 'regex',
  replace: 'reemplazar',
  'replace all': 'reemplazar todo',
  close: 'cerrar',
  'Go to line': 'Ir a línea',
  go: 'ir',
  'current match': 'coincidencia actual',
  'on line': 'en la línea',
  'replaced match on line $': 'coincidencia reemplazada en la línea $',
  'replaced $ matches': '$ coincidencias reemplazadas',
  'Fold line': 'Plegar línea',
  'Unfold line': 'Desplegar línea',
  'Folded lines': 'Líneas plegadas',
  'Unfolded lines': 'Líneas desplegadas',
  to: 'a',
  'folded code': 'código plegado',
  unfold: 'desplegar',
  'Select line': 'Seleccionar línea',
  'Delete line': 'Eliminar línea',
};

export function cursorInfoFromState(state: EditorState): EditorCursorInfo {
  const main = state.selection.main;
  const line = state.doc.lineAt(main.head);
  let selectedChars = 0;
  for (const range of state.selection.ranges) {
    selectedChars += range.to - range.from;
  }
  return {
    line: line.number,
    col: main.head - line.from + 1,
    selectedChars,
    selections: state.selection.ranges.length,
  };
}

export function selectionForTargetLocation(
  doc: EditorState['doc'],
  location: EditorTargetLocation,
): { anchor: number; head: number } {
  const clampLine = (value: number) => Math.min(Math.max(Math.trunc(value), 1), doc.lines);
  const startLine = doc.line(clampLine(location.line));
  if (location.endLine !== undefined && location.endLine >= location.line) {
    const endLine = doc.line(clampLine(location.endLine));
    return { anchor: startLine.from, head: endLine.to };
  }
  const colOffset =
    location.column !== undefined && location.column > 0
      ? Math.min(Math.trunc(location.column) - 1, startLine.length)
      : 0;
  const pos = startLine.from + colOffset;
  return { anchor: pos, head: pos };
}

export function languageExtensionFor(lang: EditorLanguageId): Extension {
  switch (lang) {
    case 'typescript':
      return javascript({ typescript: true });
    case 'tsx':
      return javascript({ typescript: true, jsx: true });
    case 'javascript':
      return javascript();
    case 'jsx':
      return javascript({ jsx: true });
    case 'vue':
      return vue();
    case 'html':
      return html();
    case 'css':
      return css();
    case 'json':
      return json();
    case 'yaml':
      return yaml();
    case 'toml':
      return StreamLanguage.define(toml);
    case 'shell':
      return StreamLanguage.define(shell);
    case 'dockerfile':
      return StreamLanguage.define(dockerFile);
    case 'sql':
      return sql();
    case 'python':
      return python();
    case 'rust':
      return rust();
    case 'markdown':
      return markdown();
    case 'plain':
      return [];
  }
}

export const zuTermHighlightStyle = HighlightStyle.define([
  { tag: [t.comment, t.lineComment, t.blockComment], color: '#6b7d93', fontStyle: 'italic' },
  { tag: [t.string, t.special(t.string), t.regexp], color: '#7ee787' },
  {
    tag: [t.keyword, t.controlKeyword, t.operatorKeyword, t.definitionKeyword, t.moduleKeyword],
    color: '#79c0ff',
    fontWeight: '600',
  },
  { tag: [t.number, t.integer, t.float, t.bool, t.null, t.atom], color: '#f2cc60' },
  { tag: [t.propertyName, t.attributeName, t.tagName], color: '#56d4dd' },
  { tag: [t.typeName, t.className, t.namespace], color: '#ffa657' },
  { tag: [t.function(t.variableName), t.function(t.definition(t.variableName))], color: '#d2a8ff' },
  { tag: t.heading, color: 'var(--accent)', fontWeight: '700' },
  { tag: t.strong, fontWeight: '700' },
  { tag: t.emphasis, fontStyle: 'italic' },
  { tag: [t.link, t.url], color: 'var(--accent)', textDecoration: 'underline' },
  { tag: t.meta, color: '#9ecbff' },
  { tag: t.invalid, color: '#fda4af', textDecoration: 'underline wavy' },
]);

export const zuTermEditorTheme = EditorView.theme(
  {
    '&': {
      height: '100%',
      backgroundColor: 'var(--bg)',
      color: 'var(--text)',
      fontFamily: "Menlo, 'JetBrains Mono', monospace",
      fontSize: '12.5px',
    },
    '&.cm-focused': {
      outline: 'none',
    },
    '.cm-scroller': {
      overflow: 'auto',
      fontFamily: 'inherit',
      lineHeight: '1.55',
    },
    '.cm-content': {
      padding: '10px 0 24px',
      caretColor: 'var(--accent)',
    },
    '.cm-line': {
      padding: '0 14px 0 8px',
    },
    '.cm-cursor, .cm-dropCursor': {
      borderLeftColor: 'var(--accent)',
      borderLeftWidth: '2px',
    },
    '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection':
      {
        backgroundColor: 'var(--accent-soft)',
      },
    '.cm-selectionMatch': {
      backgroundColor: 'rgba(0, 183, 213, 0.18)',
      outline: '1px solid rgba(0, 183, 213, 0.35)',
    },
    '.cm-gutters': {
      backgroundColor: 'var(--bg)',
      color: 'var(--muted)',
      borderRight: '1px solid var(--border)',
      fontSize: '11.5px',
      userSelect: 'none',
    },
    '.cm-lineNumbers .cm-gutterElement': {
      minWidth: '40px',
      padding: '0 10px 0 8px',
      opacity: '0.58',
    },
    '.cm-foldGutter .cm-gutterElement': {
      padding: '0 4px',
      opacity: '0.65',
      cursor: 'pointer',
    },
    '.cm-foldGutter .cm-gutterElement:hover': {
      color: 'var(--accent)',
      opacity: '1',
    },
    '.cm-activeLine': {
      backgroundColor: 'rgba(255, 255, 255, 0.035)',
    },
    '.cm-activeLineGutter': {
      backgroundColor: 'rgba(255, 255, 255, 0.04)',
      color: 'var(--text)',
      opacity: '1',
    },
    '.cm-matchingBracket': {
      backgroundColor: 'var(--accent-soft)',
      outline: '1px solid var(--accent-border)',
      color: 'var(--text)',
    },
    '.cm-nonmatchingBracket': {
      backgroundColor: 'rgba(244, 63, 94, 0.2)',
      color: '#fda4af',
    },
    '.cm-panels': {
      backgroundColor: 'var(--header-bg)',
      color: 'var(--text)',
    },
    '.cm-panels.cm-panels-top': {
      borderBottom: '1px solid var(--border)',
    },
    '.cm-panels.cm-panels-bottom': {
      borderTop: '1px solid var(--border)',
    },
    '.cm-search': {
      display: 'flex',
      flexWrap: 'wrap',
      alignItems: 'center',
      gap: '6px',
      padding: '6px 10px',
      fontSize: '11.5px',
    },
    '.cm-search br': {
      flexBasis: '100%',
      height: '0',
    },
    '.cm-search label': {
      display: 'inline-flex',
      alignItems: 'center',
      gap: '4px',
      color: 'var(--muted)',
      fontSize: '11px',
    },
    '.cm-textfield': {
      padding: '3px 7px',
      border: '1px solid var(--border-strong)',
      borderRadius: '6px',
      backgroundColor: 'var(--pane-bg)',
      color: 'var(--text)',
      fontFamily: "Menlo, 'JetBrains Mono', monospace",
      fontSize: '11.5px',
    },
    '.cm-textfield:focus': {
      outline: 'none',
      borderColor: 'var(--accent)',
    },
    '.cm-button': {
      padding: '3px 8px',
      border: '1px solid var(--border-strong)',
      borderRadius: '6px',
      backgroundImage: 'none',
      backgroundColor: 'var(--pane-bg)',
      color: 'var(--text)',
      fontSize: '11px',
      fontWeight: '600',
      cursor: 'pointer',
    },
    '.cm-button:hover': {
      borderColor: 'var(--accent)',
    },
  },
  { dark: true },
);

export function createSaveKeyBinding(onSave: () => void): KeyBinding {
  return {
    key: 'Mod-s',
    preventDefault: true,
    run: () => {
      onSave();
      return true;
    },
  };
}

export function createEditorBaseExtensions(options: { onSave: () => void }): Extension[] {
  return [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightActiveLine(),
    highlightSpecialChars(),
    history(),
    foldGutter(),
    drawSelection(),
    dropCursor(),
    EditorState.allowMultipleSelections.of(true),
    indentOnInput(),
    indentUnit.of('  '),
    EditorState.tabSize.of(2),
    syntaxHighlighting(zuTermHighlightStyle, { fallback: true }),
    bracketMatching(),
    closeBrackets(),
    rectangularSelection(),
    crosshairCursor(),
    highlightSelectionMatches(),
    search({ top: true }),
    EditorState.phrases.of(CODEMIRROR_ES_PHRASES),
    zuTermEditorTheme,
    keymap.of([
      createSaveKeyBinding(options.onSave),
      {
        key: 'Mod-h',
        preventDefault: true,
        run: openSearchPanel,
      },
      ...closeBracketsKeymap,
      ...searchKeymap,
      ...defaultKeymap,
      ...historyKeymap,
      ...foldKeymap,
      indentWithTab,
    ]),
  ];
}
