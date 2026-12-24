import assert from 'node:assert/strict';
import test from 'node:test';
import { EditorSelection, EditorState } from '@codemirror/state';
import type { EditorView } from '@codemirror/view';
import {
  CODEMIRROR_ES_PHRASES,
  createEditorBaseExtensions,
  createSaveKeyBinding,
  cursorInfoFromState,
  detectLineEnding,
  editorLanguageFromFileName,
  editorLanguageLabel,
  formatCursorStatus,
  languageExtensionFor,
  selectionForTargetLocation,
  type EditorLanguageId,
} from './editor-config.ts';

const ALL_LANGUAGES: EditorLanguageId[] = [
  'typescript',
  'tsx',
  'javascript',
  'jsx',
  'vue',
  'html',
  'css',
  'json',
  'yaml',
  'toml',
  'shell',
  'dockerfile',
  'sql',
  'python',
  'rust',
  'markdown',
  'plain',
];

test('editorLanguageFromFileName mapea extensiones, dotfiles y archivos especiales', () => {
  const cases: Array<[string, EditorLanguageId]> = [
    ['index.ts', 'typescript'],
    ['mod.mts', 'typescript'],
    ['mod.cts', 'typescript'],
    ['App.tsx', 'tsx'],
    ['main.js', 'javascript'],
    ['main.mjs', 'javascript'],
    ['main.cjs', 'javascript'],
    ['View.jsx', 'jsx'],
    ['FileViewer.vue', 'vue'],
    ['index.html', 'html'],
    ['page.htm', 'html'],
    ['icon.svg', 'html'],
    ['config.xml', 'html'],
    ['styles.css', 'css'],
    ['theme.scss', 'css'],
    ['package.json', 'json'],
    ['tsconfig.jsonc', 'json'],
    ['ci.yml', 'yaml'],
    ['compose.yaml', 'yaml'],
    ['Cargo.toml', 'toml'],
    ['deploy.sh', 'shell'],
    ['rc.bash', 'shell'],
    ['osc7.zsh', 'shell'],
    ['init.fish', 'shell'],
    ['Makefile', 'shell'],
    ['.env', 'shell'],
    ['.env.local', 'shell'],
    ['.zshrc', 'shell'],
    ['.zshenv', 'shell'],
    ['.bashrc', 'shell'],
    ['.zprofile', 'shell'],
    ['.gitignore', 'shell'],
    ['Dockerfile', 'dockerfile'],
    ['Dockerfile.prod', 'dockerfile'],
    ['schema.sql', 'sql'],
    ['schema.prisma', 'sql'],
    ['script.py', 'python'],
    ['files.rs', 'rust'],
    ['README.md', 'markdown'],
    ['guide.markdown', 'markdown'],
    ['post.mdx', 'markdown'],
    ['notes.mkd', 'markdown'],
    ['LICENSE', 'plain'],
    ['notes.txt', 'plain'],
  ];

  for (const [name, expected] of cases) {
    assert.equal(editorLanguageFromFileName(name), expected, name);
  }
});

test('editorLanguageLabel, detectLineEnding y formatCursorStatus formatean valores de UI', () => {
  assert.equal(editorLanguageLabel('typescript'), 'TypeScript');
  assert.equal(editorLanguageLabel('vue'), 'Vue');
  assert.equal(editorLanguageLabel('dockerfile'), 'Dockerfile');
  assert.equal(editorLanguageLabel('plain'), 'Texto');

  assert.equal(detectLineEnding('a\nb\n'), 'LF');
  assert.equal(detectLineEnding('a\r\nb\r\n'), 'CRLF');
  assert.equal(detectLineEnding(''), 'LF');

  assert.equal(
    formatCursorStatus({ line: 12, col: 5, selectedChars: 0, selections: 1 }),
    'Ln 12, Col 5',
  );
  assert.equal(
    formatCursorStatus({ line: 3, col: 8, selectedChars: 6, selections: 1 }),
    'Ln 3, Col 8 (6 sel)',
  );
  assert.equal(
    formatCursorStatus({ line: 4, col: 2, selectedChars: 9, selections: 3 }),
    'Ln 4, Col 2 (9 sel) · 3 cursores',
  );
});

test('cursorInfoFromState calcula línea, columna, caracteres seleccionados y multi-cursor', () => {
  const doc = 'hola\nmundo\ntercero';
  const single = EditorState.create({
    doc,
    selection: EditorSelection.cursor(7),
  });
  assert.deepEqual(cursorInfoFromState(single), {
    line: 2,
    col: 3,
    selectedChars: 0,
    selections: 1,
  });

  const multi = EditorState.create({
    doc,
    selection: EditorSelection.create([EditorSelection.range(0, 4), EditorSelection.range(5, 10)]),
    extensions: [EditorState.allowMultipleSelections.of(true)],
  });
  assert.deepEqual(cursorInfoFromState(multi), {
    line: 1,
    col: 5,
    selectedChars: 9,
    selections: 2,
  });
});

test('createEditorBaseExtensions y languageExtensionFor crean EditorState válido para todos los lenguajes', () => {
  assert.equal(CODEMIRROR_ES_PHRASES.Find, 'Buscar');
  let saved = 0;
  const binding = createSaveKeyBinding(() => {
    saved += 1;
  });
  assert.equal(binding.key, 'Mod-s');
  assert.equal(binding.preventDefault, true);
  assert.equal(binding.run?.({} as EditorView), true);
  assert.equal(saved, 1);

  const base = createEditorBaseExtensions({ onSave: () => {} });
  for (const lang of ALL_LANGUAGES) {
    const state = EditorState.create({
      doc: 'const x = 1;\n// comentario\n',
      extensions: [...base, languageExtensionFor(lang)],
    });
    assert.equal(state.doc.lines, 3, lang);
  }
});

test('selectionForTargetLocation posiciona cursor, columna, rango de líneas y acota límites', () => {
  const state = EditorState.create({ doc: 'uno\ndos\ntres\ncuatro' });

  // Línea sola: inicio de la línea 2 ("dos").
  assert.deepEqual(selectionForTargetLocation(state.doc, { line: 2 }), {
    anchor: 4,
    head: 4,
  });

  // Línea + columna (1-based): línea 3 ("tres"), columna 3 → índice de 'e'.
  assert.deepEqual(selectionForTargetLocation(state.doc, { line: 3, column: 3 }), {
    anchor: 10,
    head: 10,
  });

  // Columna fuera de rango se acota al final de la línea.
  assert.deepEqual(selectionForTargetLocation(state.doc, { line: 2, column: 999 }), {
    anchor: 7,
    head: 7,
  });

  // Rango de líneas: selecciona desde el inicio de línea 2 hasta el final de línea 3.
  assert.deepEqual(selectionForTargetLocation(state.doc, { line: 2, endLine: 3 }), {
    anchor: 4,
    head: 12,
  });

  // Límites inferiores/superiores (0 y 999).
  assert.deepEqual(selectionForTargetLocation(state.doc, { line: 0, column: 0 }), {
    anchor: 0,
    head: 0,
  });
  assert.deepEqual(selectionForTargetLocation(state.doc, { line: 999, endLine: 1000 }), {
    anchor: 13,
    head: 19,
  });
});
