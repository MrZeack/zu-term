import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import type { DirectoryListing, FileContent, FilesViewClient } from './files-client.ts';
import {
  buildBreadcrumbs,
  createFilesView,
  FILE_CONFLICT_PREFIX,
  flattenTreeRows,
  formatSaveError,
  handoffMap,
  isFileConflictError,
  parentDirOf,
  sameHandoffMap,
} from './files-view.ts';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks() {
  for (let i = 0; i < 6; i += 1) {
    await Promise.resolve();
  }
}

test('handoffMap, sameHandoffMap, parentDirOf and buildBreadcrumbs format paths cleanly', () => {
  const a = handoffMap([{ cwd: '/Users/me/repo', handoffPath: '/Users/me/repo/.handoff.md' }]);
  const b = handoffMap([{ cwd: '/Users/me/repo', handoffPath: '/Users/me/repo/.handoff.md' }]);
  const c = handoffMap([{ cwd: '/Users/me/repo', handoffPath: '/Users/me/.handoff.md' }]);
  assert.equal(sameHandoffMap(a, b), true);
  assert.equal(sameHandoffMap(a, c), false);
  assert.equal(sameHandoffMap(a, {}), false);

  assert.equal(parentDirOf('/Users/me/repo/.handoff.md'), '/Users/me/repo');
  assert.equal(parentDirOf('/file.txt'), '/');

  assert.deepEqual(buildBreadcrumbs('', '/Users/me'), []);
  assert.deepEqual(buildBreadcrumbs('/Users/me', '/Users/me'), [{ label: '~', path: '/Users/me' }]);
  assert.deepEqual(buildBreadcrumbs('/Users/me/personal/zu-term', '/Users/me'), [
    { label: '~', path: '/Users/me' },
    { label: 'personal', path: '/Users/me/personal' },
    { label: 'zu-term', path: '/Users/me/personal/zu-term' },
  ]);
  assert.deepEqual(buildBreadcrumbs('/', '/Users/me'), [{ label: '/', path: '/' }]);
  assert.deepEqual(buildBreadcrumbs('/var/log', '/Users/me'), [
    { label: '/', path: '/' },
    { label: 'var', path: '/var' },
    { label: 'log', path: '/var/log' },
  ]);
});

test('flattenTreeRows expands nested directories and filters while preserving matching parents', () => {
  const root = [
    {
      name: 'src',
      path: '/repo/src',
      kind: 'dir' as const,
      size: 0,
      hidden: false,
      isSymlink: false,
    },
    {
      name: 'README.md',
      path: '/repo/README.md',
      kind: 'file' as const,
      size: 120,
      hidden: false,
      isSymlink: false,
    },
  ];
  const children = {
    '/repo/src': [
      {
        name: 'main.rs',
        path: '/repo/src/main.rs',
        kind: 'file' as const,
        size: 50,
        hidden: false,
        isSymlink: false,
      },
    ],
  };

  const expanded = flattenTreeRows(root, { '/repo/src': true }, children, {}, '');
  assert.deepEqual(
    expanded.map((r) => [r.entry.name, r.depth]),
    [
      ['src', 0],
      ['main.rs', 1],
      ['README.md', 0],
    ],
  );

  const filtered = flattenTreeRows(root, { '/repo/src': true }, children, {}, 'main');
  assert.deepEqual(
    filtered.map((r) => r.entry.name),
    ['src', 'main.rs'],
  );
});

test('createFilesView opens browser/handoff, expands folders lazily, navigates, and drops stale reads', async () => {
  const slowFile = deferred<FileContent>();
  const fastFile = deferred<FileContent>();

  const client: FilesViewClient = {
    async listDir(path, showHidden): Promise<DirectoryListing> {
      if (path === '/repo') {
        return {
          path: '/repo',
          parent: '/',
          truncated: false,
          handoffPath: '/repo/.handoff.md',
          entries: [
            {
              name: 'docs',
              path: '/repo/docs',
              kind: 'dir',
              size: 0,
              hidden: false,
              isSymlink: false,
            },
            ...(showHidden
              ? [
                  {
                    name: '.handoff.md',
                    path: '/repo/.handoff.md',
                    kind: 'file' as const,
                    size: 99,
                    hidden: true,
                    isSymlink: false,
                  },
                ]
              : []),
          ],
        };
      }
      return {
        path,
        parent: '/repo',
        truncated: false,
        handoffPath: '/repo/.handoff.md',
        entries: [
          {
            name: 'REMOTE.md',
            path: '/repo/docs/REMOTE.md',
            kind: 'file',
            size: 40,
            hidden: false,
            isSymlink: false,
          },
        ],
      };
    },
    async readFile(path): Promise<FileContent> {
      if (path === '/repo/.handoff.md') return slowFile.promise;
      if (path === '/repo/missing') throw new Error('no existe');
      return fastFile.promise;
    },
    async writeFile(path, content): Promise<FileContent> {
      return {
        path,
        name: path.split('/').pop() ?? path,
        size: Buffer.byteLength(content, 'utf8'),
        modifiedMs: 1234,
        binary: false,
        truncated: false,
        content,
      };
    },
  };

  const view = createFilesView(client);
  view.openBrowser('/repo', '/repo/.handoff.md');
  await flushMicrotasks();
  assert.equal(view.state.open, true);
  assert.equal(view.state.sidebarVisible, true);
  assert.equal(view.state.entries.length, 1);

  view.openHandoff('/repo/docs', '/repo/.handoff.md');
  assert.equal(view.state.sidebarVisible, false);

  // Switch to another file before the first read finishes; stale response must be ignored.
  const selectSecond = view.selectFile('/repo/docs/REMOTE.md');
  fastFile.resolve({
    path: '/repo/docs/REMOTE.md',
    name: 'REMOTE.md',
    size: 40,
    modifiedMs: null,
    binary: false,
    truncated: false,
    content: '# Remote',
  });
  await selectSecond;
  assert.equal(view.state.fileContent?.name, 'REMOTE.md');

  slowFile.resolve({
    path: '/repo/.handoff.md',
    name: '.handoff.md',
    size: 99,
    modifiedMs: null,
    binary: false,
    truncated: false,
    content: '# Old Handoff',
  });
  await flushMicrotasks();
  assert.equal(
    view.state.fileContent?.name,
    'REMOTE.md',
    'stale read must not overwrite newer selection',
  );

  // Expand and collapse subfolder lazily.
  view.toggleFolder('/repo/docs');
  await flushMicrotasks();
  assert.equal(
    view.treeRows.value.some((r) => r.entry.name === 'REMOTE.md' && r.depth === 1),
    true,
  );
  view.toggleFolder('/repo/docs');
  assert.equal(
    view.treeRows.value.some((r) => r.entry.name === 'REMOTE.md'),
    false,
  );

  // Toggle hidden files, sidebar, raw markdown, wrap lines, navigate, goUp, refresh, error handling.
  view.toggleShowHidden();
  await flushMicrotasks();
  assert.equal(
    view.state.entries.some((e) => e.name === '.handoff.md'),
    true,
  );

  view.toggleSidebar();
  assert.equal(view.state.sidebarVisible, true);
  view.toggleMarkdownRaw();
  assert.equal(view.state.markdownRaw, true);
  view.toggleWrapLines();
  assert.equal(view.state.wrapLines, true);

  view.navigateTo('/repo/docs');
  await flushMicrotasks();
  assert.equal(view.state.currentDir, '/repo/docs');

  view.goUp();
  await flushMicrotasks();
  assert.equal(view.state.currentDir, '/repo');

  view.openCurrentHandoff();
  await flushMicrotasks();
  assert.equal(view.state.selectedFile, '/repo/.handoff.md');

  view.refresh();
  await flushMicrotasks();

  await view.selectFile('/repo/missing');
  assert.equal(view.state.fileError, 'no existe');

  view.close();
  assert.equal(view.state.open, false);
  assert.equal(view.state.fileContent, null);
});

test('PaneHeader, LayoutView y App integran navegador de carpetas y visualizador de handoff', async () => {
  const headerSource = await readFile(
    new URL('../pane-header/PaneHeader.vue', import.meta.url),
    'utf8',
  );
  const layoutSource = await readFile(new URL('../layout/LayoutView.vue', import.meta.url), 'utf8');
  const appSource = await readFile(new URL('../../App.vue', import.meta.url), 'utf8');

  assert.match(headerSource, /class="pane-icon handoff-badge"/);
  assert.match(headerSource, /class="pane-files"/);
  assert.match(headerSource, /browseFiles/);
  assert.match(headerSource, /showHandoff/);

  assert.match(layoutSource, /FileBrowserDialog/);
  assert.match(layoutSource, /createFilesView/);
  assert.match(layoutSource, /@browse-files="openFiles\(id\)"/);
  assert.match(layoutSource, /@show-handoff="openHandoff\(id\)"/);

  assert.match(appSource, /filesClient\.detectHandoffs/);
  assert.match(appSource, /:handoffs="handoffPaths"/);

  const viewerSource = await readFile(new URL('./FileViewer.vue', import.meta.url), 'utf8');
  const dialogSource = await readFile(new URL('./FileBrowserDialog.vue', import.meta.url), 'utf8');

  assert.match(viewerSource, /class="viewer-editor"/);
  assert.match(viewerSource, /emit\('save'\)/);
  assert.match(viewerSource, /emit\('startEdit'\)/);
  assert.match(dialogSource, /openFolderPicker/);
  assert.match(dialogSource, /openFolderWindow/);
  assert.match(dialogSource, /openInSystem/);
  assert.match(dialogSource, /confirmDiscardChanges/);
  assert.match(layoutSource, /@save-file=/);
  assert.match(layoutSource, /@open-folder-window=/);
});

test('createFilesView edita, guarda, actualiza tamaño en el árbol y protege binarios/truncados', async () => {
  const savedCalls: Array<{ path: string; content: string }> = [];
  let failNextWrite = false;

  const client: FilesViewClient = {
    async listDir(path): Promise<DirectoryListing> {
      if (path === '/repo') {
        return {
          path: '/repo',
          parent: '/',
          truncated: false,
          handoffPath: null,
          entries: [
            {
              name: 'notes.md',
              path: '/repo/notes.md',
              kind: 'file',
              size: 7,
              hidden: false,
              isSymlink: false,
            },
            {
              name: 'sub',
              path: '/repo/sub',
              kind: 'dir',
              size: 0,
              hidden: false,
              isSymlink: false,
            },
          ],
        };
      }
      return {
        path: '/repo/sub',
        parent: '/repo',
        truncated: false,
        handoffPath: null,
        entries: [
          {
            name: 'nested.txt',
            path: '/repo/sub/nested.txt',
            kind: 'file',
            size: 3,
            hidden: false,
            isSymlink: false,
          },
        ],
      };
    },
    async readFile(path): Promise<FileContent> {
      if (path === '/repo/bin.dat') {
        return {
          path,
          name: 'bin.dat',
          size: 10,
          modifiedMs: null,
          binary: true,
          truncated: false,
          content: '',
        };
      }
      if (path === '/repo/huge.log') {
        return {
          path,
          name: 'huge.log',
          size: 2_000_000,
          modifiedMs: null,
          binary: false,
          truncated: true,
          content: 'parcial',
        };
      }
      if (path === '/repo/sub/nested.txt') {
        return {
          path,
          name: 'nested.txt',
          size: 3,
          modifiedMs: null,
          binary: false,
          truncated: false,
          content: 'abc',
        };
      }
      return {
        path,
        name: 'notes.md',
        size: 7,
        modifiedMs: null,
        binary: false,
        truncated: false,
        content: '# Notas',
      };
    },
    async writeFile(path, content): Promise<FileContent> {
      if (failNextWrite) {
        failNextWrite = false;
        throw new Error('sin permiso de escritura');
      }
      savedCalls.push({ path, content });
      return {
        path,
        name: path.split('/').pop() ?? path,
        size: Buffer.byteLength(content, 'utf8'),
        modifiedMs: 9999,
        binary: false,
        truncated: false,
        content,
      };
    },
  };

  const view = createFilesView(client);
  view.openBrowser('/repo');
  await flushMicrotasks();

  // No se puede editar sin archivo cargado.
  assert.equal(view.canEdit.value, false);
  view.startEditing();
  assert.equal(view.state.editing, false);

  // Binarios y truncados no son editables.
  await view.selectFile('/repo/bin.dat');
  assert.equal(view.canEdit.value, false);
  view.startEditing();
  assert.equal(view.state.editing, false);

  await view.selectFile('/repo/huge.log');
  assert.equal(view.canEdit.value, false);
  view.startEditing();
  assert.equal(view.state.editing, false);

  // Archivo de texto editable: iniciar, modificar, fallar escritura, reintentar y guardar.
  await view.selectFile('/repo/notes.md');
  assert.equal(view.canEdit.value, true);
  view.startEditing();
  assert.equal(view.state.editing, true);
  assert.equal(view.state.draft, '# Notas');
  assert.equal(view.dirty.value, false);

  view.updateDraft('# Notas actualizadas\ncon más texto');
  assert.equal(view.dirty.value, true);

  failNextWrite = true;
  const failed = await view.saveFile();
  assert.equal(failed, false);
  assert.equal(view.state.saveError, 'sin permiso de escritura');
  assert.equal(view.dirty.value, true);

  const saved = await view.saveFile();
  assert.equal(saved, true);
  assert.equal(view.state.saveError, '');
  assert.equal(view.dirty.value, false);
  assert.equal(view.state.fileContent?.content, '# Notas actualizadas\ncon más texto');
  assert.ok(view.state.savedAt !== null);
  assert.equal(savedCalls.length, 1);
  assert.equal(
    view.state.entries.find((e) => e.path === '/repo/notes.md')?.size,
    Buffer.byteLength('# Notas actualizadas\ncon más texto', 'utf8'),
  );

  // Editar un archivo dentro de una subcarpeta expandida actualiza su tamaño en childrenByDir.
  view.toggleFolder('/repo/sub');
  await flushMicrotasks();
  await view.selectFile('/repo/sub/nested.txt');
  assert.equal(view.state.editing, false);
  view.startEditing();
  view.updateDraft('abcdef1234');
  assert.equal(await view.saveFile(), true);
  assert.equal(
    view.state.childrenByDir['/repo/sub']?.find((e) => e.path === '/repo/sub/nested.txt')?.size,
    10,
  );

  // Cancelar edición limpia draft y dirty.
  view.updateDraft('descartar');
  assert.equal(view.dirty.value, true);
  view.cancelEditing();
  assert.equal(view.state.editing, false);
  assert.equal(view.dirty.value, false);
  assert.equal(view.state.draft, '');
});

test('createFilesView detecta conflictos al guardar, permite sobrescribir o recargar del disco', async () => {
  let diskContent = 'contenido en disco';
  let diskModifiedMs = 2000;
  let diskSize = Buffer.byteLength(diskContent, 'utf8');
  const writeCalls: Array<{
    path: string;
    content: string;
    options?: { expectedModifiedMs?: number | null; expectedSize?: number | null };
  }> = [];

  const client: FilesViewClient = {
    async listDir(path): Promise<DirectoryListing> {
      return {
        path,
        parent: '/',
        truncated: false,
        handoffPath: null,
        entries: [
          {
            name: 'notes.md',
            path: '/repo/notes.md',
            kind: 'file',
            size: diskSize,
            hidden: false,
            isSymlink: false,
          },
        ],
      };
    },
    async readFile(path): Promise<FileContent> {
      return {
        path,
        name: 'notes.md',
        size: diskSize,
        modifiedMs: diskModifiedMs,
        binary: false,
        truncated: false,
        content: diskContent,
      };
    },
    async writeFile(path, content, options): Promise<FileContent> {
      writeCalls.push(options ? { path, content, options } : { path, content });
      const mtimeMismatch =
        options?.expectedModifiedMs != null && options.expectedModifiedMs !== diskModifiedMs;
      const sizeMismatch = options?.expectedSize != null && options.expectedSize !== diskSize;
      if (mtimeMismatch || sizeMismatch) {
        throw new Error(`${FILE_CONFLICT_PREFIX}El archivo cambió en disco mientras lo editabas.`);
      }
      diskContent = content;
      diskModifiedMs += 1000;
      diskSize = Buffer.byteLength(content, 'utf8');
      return {
        path,
        name: 'notes.md',
        size: diskSize,
        modifiedMs: diskModifiedMs,
        binary: false,
        truncated: false,
        content: diskContent,
      };
    },
  };

  assert.equal(isFileConflictError(`${FILE_CONFLICT_PREFIX}cambió`), true);
  assert.equal(isFileConflictError(new Error(`${FILE_CONFLICT_PREFIX}cambió`)), true);
  assert.equal(isFileConflictError(new Error('permiso denegado')), false);
  assert.equal(
    formatSaveError(new Error(`${FILE_CONFLICT_PREFIX} El archivo cambió. `)),
    'El archivo cambió.',
  );

  const view = createFilesView(client);
  view.openBrowser('/repo');
  await flushMicrotasks();
  await view.selectFile('/repo/notes.md');
  view.startEditing();
  view.updateDraft('borrador local');

  // Simulate external agent editing the file on disk.
  diskContent = 'editado por agente';
  diskModifiedMs = 5000;
  diskSize = Buffer.byteLength(diskContent, 'utf8');

  assert.equal(await view.saveFile(), false);
  assert.deepEqual(writeCalls[0]?.options, { expectedModifiedMs: 2000, expectedSize: 18 });
  assert.equal(view.state.saveConflict, true);
  assert.equal(view.state.saveError, 'El archivo cambió en disco mientras lo editabas.');
  assert.equal(view.state.draft, 'borrador local');
  assert.equal(view.dirty.value, true);

  // Force save omits expectations and clears conflict.
  assert.equal(await view.saveFile(true), true);
  assert.deepEqual(writeCalls[1]?.options, {});
  assert.equal(view.state.saveConflict, false);
  assert.equal(view.state.saveError, '');
  assert.equal(view.state.fileContent?.content, 'borrador local');

  // Simulate another conflict followed by reloadCurrentFile.
  view.updateDraft('segundo borrador');
  diskContent = 'tercera versión externa';
  diskModifiedMs = 9000;
  diskSize = Buffer.byteLength(diskContent, 'utf8');
  assert.equal(await view.saveFile(), false);
  assert.equal(view.state.saveConflict, true);

  await view.reloadCurrentFile();
  assert.equal(view.state.saveConflict, false);
  assert.equal(view.state.editing, false);
  assert.equal(view.state.fileContent?.content, 'tercera versión externa');
});

test('todos los comandos Tauri de lib.rs están declarados en build.rs y capabilities/default.json', async () => {
  const libRs = await readFile(new URL('../../../src-tauri/src/lib.rs', import.meta.url), 'utf8');
  const buildRs = await readFile(new URL('../../../src-tauri/build.rs', import.meta.url), 'utf8');
  const capJson = JSON.parse(
    await readFile(
      new URL('../../../src-tauri/capabilities/default.json', import.meta.url),
      'utf8',
    ),
  ) as { permissions: string[] };

  const handlerMatch = libRs.match(/tauri::generate_handler!\[([\s\S]*?)\]/);
  assert.ok(handlerMatch?.[1], 'debe existir tauri::generate_handler! en lib.rs');
  const libCommands = handlerMatch[1]
    .split(',')
    .map((entry) => entry.trim())
    .filter(Boolean)
    .map((entry) => entry.split('::').pop()!);

  const buildMatch = buildRs.match(/const COMMANDS:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/);
  assert.ok(buildMatch?.[1], 'debe existir COMMANDS en build.rs');
  const buildCommands = new Set(
    Array.from(buildMatch[1].matchAll(/"([a-z0-9_]+)"/g), (m) => m[1]!),
  );
  const permissions = new Set(capJson.permissions);

  for (const cmd of libCommands) {
    assert.equal(buildCommands.has(cmd), true, `falta "${cmd}" en build.rs COMMANDS`);
    const perm = `allow-${cmd.replaceAll('_', '-')}`;
    assert.equal(permissions.has(perm), true, `falta "${perm}" en capabilities/default.json`);
  }
});

test('createFilesView.openFileInEditor abre archivos de texto en el editor con ubicación y protege binarios/truncados', async () => {
  const listedDirs: string[] = [];
  const client: FilesViewClient = {
    async listDir(path): Promise<DirectoryListing> {
      listedDirs.push(path);
      return {
        path,
        parent: '/',
        truncated: false,
        handoffPath: null,
        entries: [],
      };
    },
    async readFile(path): Promise<FileContent> {
      if (path.endsWith('.bin')) {
        return {
          path,
          name: 'data.bin',
          size: 8,
          modifiedMs: null,
          binary: true,
          truncated: false,
          content: '',
        };
      }
      if (path.endsWith('.huge')) {
        return {
          path,
          name: 'big.huge',
          size: 2_000_000,
          modifiedMs: null,
          binary: false,
          truncated: true,
          content: 'parcial',
        };
      }
      return {
        path,
        name: path.split('/').pop() ?? path,
        size: 12,
        modifiedMs: 100,
        binary: false,
        truncated: false,
        content: 'uno\ndos\ntres',
      };
    },
    async writeFile(path, content): Promise<FileContent> {
      return {
        path,
        name: path.split('/').pop() ?? path,
        size: Buffer.byteLength(content, 'utf8'),
        modifiedMs: 200,
        binary: false,
        truncated: false,
        content,
      };
    },
  };

  const view = createFilesView(client);

  // Dentro del cwd: conserva el cwd como base y aplica targetLocation.
  await view.openFileInEditor(
    '/repo/',
    '/repo/src/main.rs',
    { line: 2, endLine: 3 },
    '/repo/.handoff.md',
  );
  assert.equal(view.state.open, true);
  assert.equal(view.state.sidebarVisible, false);
  assert.equal(listedDirs.at(-1), '/repo/');
  assert.equal(view.state.selectedFile, '/repo/src/main.rs');
  assert.equal(view.state.editing, true);
  assert.deepEqual(view.state.targetLocation, { line: 2, endLine: 3 });

  // Fuera del cwd: usa la carpeta padre del archivo y limpia targetLocation si no viene.
  await view.openFileInEditor('/repo', '/other/dir/notes.md');
  assert.equal(listedDirs.at(-1), '/other/dir');
  assert.equal(view.state.editing, true);
  assert.equal(view.state.targetLocation, null);

  // Binarios y truncados no entran en modo edición ni guardan targetLocation.
  await view.openFileInEditor('/repo', '/repo/data.bin', { line: 5 });
  assert.equal(view.state.editing, false);
  assert.equal(view.state.targetLocation, null);

  await view.openFileInEditor('/repo', '/repo/big.huge', { line: 5 });
  assert.equal(view.state.editing, false);
  assert.equal(view.state.targetLocation, null);

  // Cancelar edición resetea targetLocation.
  await view.openFileInEditor('/repo', '/repo/src/main.rs', { line: 2, column: 3 });
  assert.deepEqual(view.state.targetLocation, { line: 2, column: 3 });
  view.cancelEditing();
  assert.equal(view.state.targetLocation, null);
});

test('TerminalPane y LayoutView abren enlaces de texto del terminal en el editor sin romper el chunk lazy', async () => {
  const terminalSource = await readFile(
    new URL('../terminal/TerminalPane.vue', import.meta.url),
    'utf8',
  );
  const layoutSource = await readFile(new URL('../layout/LayoutView.vue', import.meta.url), 'utf8');
  const viewerSource = await readFile(new URL('./FileViewer.vue', import.meta.url), 'utf8');
  const filesViewSource = await readFile(new URL('./files-view.ts', import.meta.url), 'utf8');

  assert.match(terminalSource, /openFile:/);
  assert.match(terminalSource, /linkClient\s*\.openFromTerminal/);
  assert.match(terminalSource, /result\.kind === 'editor'/);
  assert.match(layoutSource, /files\.openFileInEditor/);
  assert.match(layoutSource, /@open-file=/);
  assert.match(viewerSource, /:target-location="targetLocation"/);

  // FileViewer y files-view no deben importar editor-config.ts estáticamente (CodeMirror es lazy).
  assert.doesNotMatch(viewerSource, /from\s+['"]\.\/editor-config\.ts['"]/);
  assert.doesNotMatch(filesViewSource, /from\s+['"]\.\/editor-config\.ts['"]/);
});
