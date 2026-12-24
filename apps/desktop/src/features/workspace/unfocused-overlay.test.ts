import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { buildUnfocusedWorkspaceDisplay } from './unfocused-overlay.ts';

test('buildUnfocusedWorkspaceDisplay muestra el workspace cuando la ventana pierde foco', () => {
  const hidden = buildUnfocusedWorkspaceDisplay({
    focused: true,
    workspaceName: 'zu-term',
    workspaceDirty: true,
    paneCount: 3,
    activePaneName: 'api',
    activePaneCwd: '/Users/me/personal/zu-term',
    home: '/Users/me',
    attentionCount: 2,
  });
  assert.equal(hidden.visible, false);

  const visible = buildUnfocusedWorkspaceDisplay({
    focused: false,
    workspaceName: '  zu-term  ',
    workspaceDirty: true,
    paneCount: 3,
    activePaneName: 'api',
    activePaneCwd: '/Users/me/personal/zu-term',
    home: '/Users/me',
    attentionCount: 2,
  });
  assert.deepEqual(visible, {
    visible: true,
    kicker: 'WORKSPACE',
    title: 'zu-term',
    subtitle: '3 splits · ~/personal/zu-term',
    dirty: true,
    attentionLabel: '2 splits con actividad',
  });
});

test('buildUnfocusedWorkspaceDisplay usa nombre de split, carpeta o app si no hay workspace', () => {
  const byPaneName = buildUnfocusedWorkspaceDisplay({
    focused: false,
    workspaceName: '   ',
    workspaceDirty: true,
    paneCount: 1,
    activePaneName: '  backend  ',
    activePaneCwd: '/Users/me/code/api',
    home: '/Users/me',
    attentionCount: 1,
  });
  assert.deepEqual(byPaneName, {
    visible: true,
    kicker: 'SIN WORKSPACE',
    title: 'backend',
    subtitle: '1 split · ~/code/api',
    dirty: false,
    attentionLabel: '1 split con actividad',
  });

  const byCwd = buildUnfocusedWorkspaceDisplay({
    focused: false,
    workspaceName: null,
    workspaceDirty: false,
    paneCount: 2,
    activePaneName: undefined,
    activePaneCwd: '/Users/me/code/web///',
    home: '/Users/me',
    attentionCount: 0,
  });
  assert.equal(byCwd.title, 'web');
  assert.equal(byCwd.subtitle, '2 splits · ~/code/web///');
  assert.equal(byCwd.attentionLabel, null);

  const rootFallback = buildUnfocusedWorkspaceDisplay({
    focused: false,
    workspaceName: undefined,
    workspaceDirty: false,
    paneCount: 1,
    activePaneCwd: '/',
    home: '/Users/me',
  });
  assert.equal(rootFallback.title, 'Zu Term');
  assert.equal(rootFallback.subtitle, '1 split · /');
  assert.equal(rootFallback.attentionLabel, null);

  const emptyFallback = buildUnfocusedWorkspaceDisplay({
    focused: false,
    workspaceName: null,
    workspaceDirty: false,
    paneCount: 1,
  });
  assert.equal(emptyFallback.title, 'Zu Term');
  assert.equal(emptyFallback.subtitle, '1 split');
});

test('UnfocusedWorkspaceOverlay.vue y App.vue integran el overlay no bloqueante sin role=dialog', async () => {
  const overlaySource = await readFile(
    new URL('./UnfocusedWorkspaceOverlay.vue', import.meta.url),
    'utf8',
  );
  const appSource = await readFile(new URL('../../App.vue', import.meta.url), 'utf8');

  assert.match(overlaySource, /pointer-events:\s*none/);
  assert.match(overlaySource, /grid-template-columns:\s*minmax\(0,\s*1fr\)/);
  assert.match(overlaySource, /z-index:\s*25/);
  assert.match(overlaySource, /prefers-reduced-motion:\s*reduce/);
  assert.match(overlaySource, /aria-hidden="true"/);
  assert.doesNotMatch(overlaySource, /role="dialog"/);

  assert.match(appSource, /appWindow\.onFocusChanged/);
  assert.match(appSource, /window\.addEventListener\('blur',\s*onWindowBlur\)/);
  assert.match(appSource, /window\.removeEventListener\('blur',\s*onWindowBlur\)/);
  assert.match(appSource, /unlistenWindowFocus\?\.\(\)/);
  assert.match(appSource, /<UnfocusedWorkspaceOverlay/);
});
