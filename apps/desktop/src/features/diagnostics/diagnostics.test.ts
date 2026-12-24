import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import {
  BACKLOG_WARN_BYTES,
  createLagMonitor,
  createLogLimiter,
  createOutputBacklog,
  describeLogArgs,
  formatBacklog,
} from './diagnostics.ts';

test('describe argumentos de consola: errores con stack, objetos como JSON y límite', () => {
  const error = new Error('falló');
  error.stack = 'Error: falló\n    at f (app.js:1:2)';
  assert.equal(describeLogArgs(['texto', 3, null, undefined]), 'texto 3 null undefined');
  assert.equal(describeLogArgs([error]), 'Error: falló\n    at f (app.js:1:2)');
  assert.equal(describeLogArgs([{ a: 1 }]), '{"a":1}');
  const circular: Record<string, unknown> = {};
  circular.self = circular;
  assert.equal(describeLogArgs([circular]), '[object Object]');
  assert.equal(describeLogArgs(['x'.repeat(5000)]).length, 4001);
});

test('el monitor de event loop reporta solo bloqueos con la página visible', () => {
  const lags: number[] = [];
  let now = 0;
  let visible = true;
  const monitor = createLagMonitor({
    intervalMs: 1000,
    thresholdMs: 2500,
    now: () => now,
    isVisible: () => visible,
    onLag: (lagMs) => lags.push(lagMs),
  });
  monitor.start();
  now = 1000;
  monitor.tick();
  now = 2050;
  monitor.tick();
  assert.deepEqual(lags, []);
  now = 6050; // 4 s since the previous tick: 3 s late.
  monitor.tick();
  assert.deepEqual(lags, [3000]);
  visible = false;
  now = 20_000;
  monitor.tick();
  assert.deepEqual(lags, [3000]);
  visible = true;
  now = 21_000;
  monitor.tick();
  assert.deepEqual(lags, [3000]);
});

test('el backlog de salida suma lo escrito y resta lo procesado por xterm', () => {
  const backlog = createOutputBacklog();
  backlog.add('p1', 100);
  backlog.add('p1', 50);
  backlog.add('p2', 400);
  backlog.done('p1', 100);
  assert.deepEqual(backlog.top(5), [
    { paneId: 'p2', pendingBytes: 400 },
    { paneId: 'p1', pendingBytes: 50 },
  ]);
  backlog.done('p2', 400);
  assert.deepEqual(backlog.top(5), [{ paneId: 'p1', pendingBytes: 50 }]);
  backlog.remove('p1');
  assert.deepEqual(backlog.top(5), []);
  assert.equal(formatBacklog([]), 'sin salida pendiente');
  assert.equal(
    formatBacklog([{ paneId: 'p2', pendingBytes: 3 * 1024 * 1024 }]),
    'p2: 3.0 MiB pendientes',
  );
});

test('el backlog avisa una vez al superar el umbral y rearma al vaciarse', () => {
  const backlog = createOutputBacklog();
  assert.equal(backlog.add('p1', BACKLOG_WARN_BYTES - 1), false);
  assert.equal(backlog.add('p1', 1), true);
  assert.equal(backlog.add('p1', 1024), false);
  backlog.done('p1', BACKLOG_WARN_BYTES + 1024);
  assert.equal(backlog.add('p1', BACKLOG_WARN_BYTES), true);
});

test('el limitador evita inundar el log y cuenta lo descartado', () => {
  let now = 0;
  const limiter = createLogLimiter({ maxPerWindow: 2, windowMs: 60_000, now: () => now });
  assert.deepEqual(limiter.admit(), { admit: true, dropped: 0 });
  assert.deepEqual(limiter.admit(), { admit: true, dropped: 0 });
  assert.deepEqual(limiter.admit(), { admit: false, dropped: 0 });
  assert.deepEqual(limiter.admit(), { admit: false, dropped: 0 });
  now = 60_000;
  assert.deepEqual(limiter.admit(), { admit: true, dropped: 2 });
  assert.deepEqual(limiter.admit(), { admit: true, dropped: 0 });
});

test('la app instala el diagnóstico, responde al cierre y mide la salida de cada terminal', async () => {
  const read = (path: string) => readFile(new URL(path, import.meta.url), 'utf8');
  const [main, app, pane, install, status] = await Promise.all([
    read('../../main.ts'),
    read('../../App.vue'),
    read('../terminal/TerminalPane.vue'),
    read('./install-diagnostics.ts'),
    read('../status/StatusBar.vue'),
  ]);
  // Installed before the app mounts, so startup errors are recorded too.
  assert.match(main, /installDiagnostics\(\);\s*\n\s*createApp/);
  // A close request is answered at once, before any dialog work.
  assert.match(app, /onCloseRequested\(\(event\) => \{\s*sendHeartbeat\(\);/);
  assert.match(app, /'zu-term:\/\/request-close', \(\) => \{\s*sendHeartbeat\(\);/);
  assert.match(pane, /outputBacklog\.add\(/);
  assert.match(pane, /term\.write\(event\.data, \(\) => outputBacklog\.done\(/);
  assert.match(pane, /outputBacklog\.remove\(props\.paneId\)/);
  assert.match(pane, /logDiagnostic\('warn', 'webgl'/);
  assert.match(install, /'unhandledrejection'/);
  assert.match(install, /console\.error = /);
  assert.match(install, /visibilitychange/);
  assert.match(status, /emit\('openLog'\)/);
});
