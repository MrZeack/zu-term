import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { WORKSPACE_OVERLAY_CHANGED_EVENT } from '../config/config-client.ts';
import {
  buildUnfocusedWorkspaceDisplay,
  createOverlayActivityTracker,
  POINTER_AWAY_DELAY_MS,
  POINTER_AWAY_TYPING_GRACE_MS,
  shouldShowWorkspaceOverlay,
  SYSTEM_OVERLAY_EVENT,
} from './unfocused-overlay.ts';

function createFakeTimers() {
  let nextId = 1;
  let now = 0;
  const tasks = new Map<number, { runAt: number; callback: () => void }>();
  return {
    timers: {
      setTimeout(callback: () => void, ms: number) {
        const id = nextId++;
        tasks.set(id, { runAt: now + ms, callback });
        return id;
      },
      clearTimeout(id: number) {
        tasks.delete(id);
      },
    },
    advance(ms: number) {
      const target = now + ms;
      for (;;) {
        let nextEntry: [number, { runAt: number; callback: () => void }] | null = null;
        for (const entry of tasks.entries()) {
          if (entry[1].runAt <= target && (!nextEntry || entry[1].runAt < nextEntry[1].runAt)) {
            nextEntry = entry;
          }
        }
        if (!nextEntry) break;
        const [id, task] = nextEntry;
        now = task.runAt;
        tasks.delete(id);
        task.callback();
      }
      now = target;
    },
    pendingCount: () => tasks.size,
  };
}

test('SYSTEM_OVERLAY_EVENT y WORKSPACE_OVERLAY_CHANGED_EVENT coinciden con Rust', async () => {
  const rustOverlaySource = await readFile(
    new URL('../../../src-tauri/src/system_overlay.rs', import.meta.url),
    'utf8',
  );
  assert.ok(
    rustOverlaySource.includes(`pub const SYSTEM_OVERLAY_EVENT: &str = "${SYSTEM_OVERLAY_EVENT}";`),
  );

  const rustStoreSource = await readFile(
    new URL('../../../src-tauri/src/workspace_store.rs', import.meta.url),
    'utf8',
  );
  assert.ok(
    rustStoreSource.includes(
      `pub const WORKSPACE_OVERLAY_CHANGED_EVENT: &str = "${WORKSPACE_OVERLAY_CHANGED_EVENT}";`,
    ),
  );
});

test('shouldShowWorkspaceOverlay y buildUnfocusedWorkspaceDisplay combinan todas las señales', () => {
  assert.equal(
    shouldShowWorkspaceOverlay({
      focused: true,
      pageHidden: false,
      systemOverlayActive: false,
      pointerAwayIdle: false,
    }),
    false,
  );
  assert.equal(shouldShowWorkspaceOverlay({ focused: false }), true);
  assert.equal(shouldShowWorkspaceOverlay({ focused: true, pageHidden: true }), true);
  assert.equal(shouldShowWorkspaceOverlay({ focused: true, systemOverlayActive: true }), true);
  assert.equal(shouldShowWorkspaceOverlay({ focused: true, pointerAwayIdle: true }), true);
  assert.equal(
    shouldShowWorkspaceOverlay({
      enabled: false,
      focused: false,
      pageHidden: true,
      systemOverlayActive: true,
      pointerAwayIdle: true,
    }),
    false,
  );

  const disabledDisplay = buildUnfocusedWorkspaceDisplay({
    enabled: false,
    focused: false,
    pageHidden: true,
    systemOverlayActive: true,
    pointerAwayIdle: true,
    workspaceName: 'zu-term',
    workspaceDirty: true,
    paneCount: 2,
  });
  assert.equal(disabledDisplay.visible, false);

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

  const overlayVisible = buildUnfocusedWorkspaceDisplay({
    focused: true,
    systemOverlayActive: true,
    workspaceName: 'zu-term',
    workspaceDirty: false,
    paneCount: 2,
    activePaneCwd: '/Users/me/personal/zu-term',
    home: '/Users/me',
  });
  assert.equal(overlayVisible.visible, true);

  const pageHiddenVisible = buildUnfocusedWorkspaceDisplay({
    focused: true,
    pageHidden: true,
    workspaceName: 'zu-term',
    workspaceDirty: false,
    paneCount: 1,
  });
  assert.equal(pageHiddenVisible.visible, true);

  const pointerAwayVisible = buildUnfocusedWorkspaceDisplay({
    focused: true,
    pointerAwayIdle: true,
    workspaceName: 'zu-term',
    workspaceDirty: false,
    paneCount: 1,
  });
  assert.equal(pointerAwayVisible.visible, true);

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

test('createOverlayActivityTracker gestiona salida del cursor, escritura, modificadores y foco', () => {
  const fake = createFakeTimers();
  const changes: boolean[] = [];
  const tracker = createOverlayActivityTracker({
    onChange: (idle) => changes.push(idle),
    timers: fake.timers,
  });

  // Salir de la ventana programa el aviso tras POINTER_AWAY_DELAY_MS.
  tracker.onPointerLeave();
  fake.advance(POINTER_AWAY_DELAY_MS - 1);
  assert.deepEqual(changes, []);
  fake.advance(1);
  assert.deepEqual(changes, [true]);

  // Modificadores puros no ocultan el modal mientras el cursor sigue fuera.
  for (const key of ['Control', 'Meta', 'Alt', 'Shift', 'CapsLock']) {
    tracker.onKeyActivity(key);
  }
  assert.deepEqual(changes, [true]);

  // Una tecla real oculta el modal y extiende la gracia POINTER_AWAY_TYPING_GRACE_MS.
  tracker.onKeyActivity('a');
  assert.deepEqual(changes, [true, false]);
  fake.advance(POINTER_AWAY_TYPING_GRACE_MS - 500);
  tracker.onKeyActivity('b');
  fake.advance(POINTER_AWAY_TYPING_GRACE_MS - 1);
  assert.deepEqual(changes, [true, false]);
  fake.advance(1);
  assert.deepEqual(changes, [true, false, true]);

  // Volver a entrar con el ratón oculta de inmediato y cancela timers pendientes.
  tracker.onPointerInside();
  assert.deepEqual(changes, [true, false, true, false]);
  assert.equal(fake.pendingCount(), 0);

  // Salir y reentrar antes del plazo cancela el aviso.
  tracker.onPointerLeave();
  fake.advance(POINTER_AWAY_DELAY_MS - 100);
  tracker.onPointerInside();
  fake.advance(POINTER_AWAY_DELAY_MS);
  assert.deepEqual(changes, [true, false, true, false]);

  // Perder el foco cancela el timer y limpia pointerAwayIdle; recuperar foco resetea dentro.
  tracker.onPointerLeave();
  fake.advance(POINTER_AWAY_DELAY_MS);
  assert.deepEqual(changes, [true, false, true, false, true]);
  tracker.setFocused(false);
  assert.deepEqual(changes, [true, false, true, false, true, false]);
  assert.equal(fake.pendingCount(), 0);
  tracker.onPointerLeave();
  fake.advance(POINTER_AWAY_DELAY_MS * 2);
  assert.deepEqual(changes, [true, false, true, false, true, false]);
  tracker.setFocused(true);
  fake.advance(POINTER_AWAY_DELAY_MS * 2);
  assert.deepEqual(changes, [true, false, true, false, true, false]);

  // Deshabilitar cancela timers, limpia pointerAwayIdle e ignora salida/teclas hasta reactivar.
  tracker.onPointerLeave();
  fake.advance(POINTER_AWAY_DELAY_MS);
  assert.deepEqual(changes, [true, false, true, false, true, false, true]);
  tracker.setEnabled(false);
  assert.deepEqual(changes, [true, false, true, false, true, false, true, false]);
  assert.equal(fake.pendingCount(), 0);
  tracker.onPointerLeave();
  tracker.onKeyActivity('x');
  fake.advance(POINTER_AWAY_DELAY_MS * 2);
  assert.deepEqual(changes, [true, false, true, false, true, false, true, false]);
  tracker.setEnabled(true);
  fake.advance(POINTER_AWAY_DELAY_MS * 2);
  assert.deepEqual(changes, [true, false, true, false, true, false, true, false]);
  tracker.onPointerLeave();
  fake.advance(POINTER_AWAY_DELAY_MS);
  assert.deepEqual(changes, [true, false, true, false, true, false, true, false, true]);
  tracker.setEnabled(false);
  assert.deepEqual(changes, [true, false, true, false, true, false, true, false, true, false]);

  // dispose cancela timers pendientes sin emitir.
  tracker.onPointerLeave();
  tracker.dispose();
  fake.advance(POINTER_AWAY_DELAY_MS * 2);
  assert.deepEqual(changes, [true, false, true, false, true, false, true, false, true, false]);
});

test('UnfocusedWorkspaceOverlay.vue y App.vue integran todas las señales del overlay', async () => {
  const overlaySource = await readFile(
    new URL('./UnfocusedWorkspaceOverlay.vue', import.meta.url),
    'utf8',
  );
  const appSource = await readFile(new URL('../../App.vue', import.meta.url), 'utf8');
  const toolbarSource = await readFile(
    new URL('../toolbar/AppToolbar.vue', import.meta.url),
    'utf8',
  );
  const menuSource = await readFile(new URL('./WorkspaceMenu.vue', import.meta.url), 'utf8');

  assert.match(menuSource, /role="switch"/);
  assert.match(menuSource, /toggleWorkspaceOverlay/);
  assert.match(toolbarSource, /workspaceOverlayEnabled/);
  assert.match(toolbarSource, /toggleWorkspaceOverlay/);

  assert.match(overlaySource, /pointer-events:\s*none/);
  assert.match(overlaySource, /grid-template-columns:\s*minmax\(0,\s*1fr\)/);
  assert.match(overlaySource, /z-index:\s*25/);
  assert.match(overlaySource, /prefers-reduced-motion:\s*reduce/);
  assert.match(overlaySource, /aria-hidden="true"/);
  assert.doesNotMatch(overlaySource, /role="dialog"/);

  assert.match(appSource, /appWindow\.onFocusChanged/);
  assert.match(appSource, /appWindow\.isFocused/);
  assert.match(appSource, /SYSTEM_OVERLAY_EVENT/);
  assert.match(appSource, /pageHidden/);
  assert.match(appSource, /createOverlayActivityTracker/);
  assert.match(appSource, /window\.addEventListener\('blur',\s*onWindowBlur\)/);
  assert.match(appSource, /window\.removeEventListener\('blur',\s*onWindowBlur\)/);
  assert.match(appSource, /document\.addEventListener\('mouseenter'/);
  assert.match(appSource, /document\.addEventListener\('mouseleave'/);
  assert.match(appSource, /window\.addEventListener\('pointermove'/);
  assert.match(appSource, /window\.addEventListener\('pointerdown'/);
  assert.match(appSource, /window\.addEventListener\('wheel'/);
  assert.match(appSource, /document\.removeEventListener\('mouseenter'/);
  assert.match(appSource, /document\.removeEventListener\('mouseleave'/);
  assert.match(appSource, /window\.removeEventListener\('pointermove'/);
  assert.match(appSource, /window\.removeEventListener\('pointerdown'/);
  assert.match(appSource, /window\.removeEventListener\('wheel'/);
  assert.match(appSource, /overlayActivity\.dispose\(\)/);
  assert.match(appSource, /unlistenWindowFocus\?\.\(\)/);
  assert.match(appSource, /unlistenSystemOverlay\?\.\(\)/);
  assert.match(appSource, /WORKSPACE_OVERLAY_CHANGED_EVENT/);
  assert.match(appSource, /configClient\.setWorkspaceOverlay/);
  assert.match(appSource, /workspaceOverlayEnabled/);
  assert.match(appSource, /unlistenWorkspaceOverlay\?\.\(\)/);
  assert.match(appSource, /<UnfocusedWorkspaceOverlay/);
});
