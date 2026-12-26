import assert from 'node:assert/strict';
import test from 'node:test';
import {
  APPROVAL_ARM_MS,
  buildRemoteWindowSummary,
  canConfirmApproval,
  DEFAULT_REMOTE_STATUS,
  remoteToolbarLabel,
  sameRemoteWindowSummary,
  startApproval,
} from './remote.ts';

test('buildRemoteWindowSummary includes only panes with live PTYs and preserves agent + git metadata', () => {
  const summary = buildRemoteWindowSummary({
    windowId: 'main',
    workspaceId: 'ws-1',
    workspaceName: 'zu-term',
    activePaneId: 'pane-1',
    panes: {
      'pane-1': {
        id: 'pane-1',
        historyId: 'h1',
        cwd: '/Users/me/personal/zu-term',
        terminalTitle: 'claude',
        command: 'claude',
        agent: { provider: 'claude', sessionId: 'sess-1' },
        attention: { kind: 'notification', message: 'Esperando confirmación' },
      },
      'pane-2': {
        id: 'pane-2',
        historyId: 'h2',
        cwd: '/tmp',
        terminalTitle: 'pending',
      },
    },
    ptyIds: { 'pane-1': 7 },
    terminalSizes: { 'pane-1': { cols: 120, rows: 40 } },
    gitBranches: {
      '/Users/me/personal/zu-term': {
        branch: 'main',
      },
    },
  });

  assert.equal(summary.panes.length, 1);
  assert.deepEqual(summary.panes[0], {
    paneId: 'pane-1',
    ptyId: 7,
    title: 'claude',
    cwd: '/Users/me/personal/zu-term',
    branch: 'main',
    command: 'claude',
    agent: { provider: 'claude', sessionId: 'sess-1' },
    cols: 120,
    rows: 40,
    attention: { kind: 'notification', message: 'Esperando confirmación' },
  });

  assert.equal(sameRemoteWindowSummary(summary, { ...summary }), true);
  assert.equal(sameRemoteWindowSummary(summary, { ...summary, activePaneId: 'pane-2' }), false);
});

test('remoteToolbarLabel reflects connection state and active viewers', () => {
  assert.equal(remoteToolbarLabel(DEFAULT_REMOTE_STATUS), 'Remoto');
  assert.equal(
    remoteToolbarLabel({ ...DEFAULT_REMOTE_STATUS, state: 'connecting' }),
    'Conectando…',
  );
  assert.equal(
    remoteToolbarLabel({ ...DEFAULT_REMOTE_STATUS, state: 'connected', viewers: 0 }),
    'Remoto',
  );
  assert.equal(
    remoteToolbarLabel({ ...DEFAULT_REMOTE_STATUS, state: 'connected', viewers: 2 }),
    'Remoto · 2',
  );
});

test('la barra avisa cuando un celular espera aprobación', () => {
  const pending = {
    ...DEFAULT_REMOTE_STATUS,
    state: 'connected' as const,
    pendingClients: ['AAAA'],
  };
  assert.equal(remoteToolbarLabel(pending), 'Remoto · aprobar 1');
  assert.deepEqual(DEFAULT_REMOTE_STATUS.pendingClients, []);
  assert.deepEqual(DEFAULT_REMOTE_STATUS.authorizedClients, []);
});

test('el diálogo Remoto aprueba, rechaza y quita celulares por su huella', async () => {
  const { readFile } = await import('node:fs/promises');
  const dialog = await readFile(new URL('./RemoteDialog.vue', import.meta.url), 'utf8');
  const client = await readFile(new URL('./remote-client.ts', import.meta.url), 'utf8');
  const app = await readFile(new URL('../../App.vue', import.meta.url), 'utf8');

  assert.match(dialog, /v-for="fingerprint in status\.pendingClients"/);
  // Approving takes a second, delayed step on a frozen fingerprint.
  assert.doesNotMatch(dialog, /emit\('authorize', fingerprint, true\)/);
  assert.match(dialog, /startApproval\(fingerprint, Date\.now\(\)\)/);
  assert.match(dialog, /emit\('authorize', approval\.value\.fingerprint, true\)/);
  assert.match(dialog, /emit\('authorize', fingerprint, false\)/);
  assert.match(dialog, /v-for="fingerprint in status\.authorizedClients"/);
  assert.match(dialog, /emit\('revoke', fingerprint\)/);
  assert.match(
    client,
    /invoke<RemoteStatus>\('remote_authorize_client', \{ fingerprint, allow \}\)/,
  );
  assert.match(client, /invoke<RemoteStatus>\('remote_revoke_client', \{ fingerprint \}\)/);
  assert.match(app, /@authorize="/);
  assert.match(app, /@revoke="/);
  // A new request opens the dialog so it is not missed.
  assert.match(app, /pendingClients\.length > previousPending/);
});

test('la aprobación de un celular fija la huella y se arma tras una pausa', () => {
  const approval = startApproval('BBBB', 1000);
  assert.deepEqual(approval, { fingerprint: 'BBBB', armedAt: 1000 + APPROVAL_ARM_MS });
  assert.ok(APPROVAL_ARM_MS >= 500);
  // A click right away (the dialog just opened, or a double click) does nothing.
  assert.equal(canConfirmApproval(approval, ['AAAA', 'BBBB'], 1000), false);
  assert.equal(canConfirmApproval(approval, ['AAAA', 'BBBB'], approval.armedAt), true);
  // The list moved and the key is gone: nothing to approve.
  assert.equal(canConfirmApproval(approval, ['AAAA', 'CCCC'], approval.armedAt), false);
  assert.equal(canConfirmApproval(null, ['BBBB'], approval.armedAt), false);
});

test('no trae ningún relay predeterminado: el usuario elige el suyo', () => {
  assert.equal(DEFAULT_REMOTE_STATUS.serverUrl, '');
});

test('buildRemoteWindowSummary adjunta agent.usage por proveedor o por split (Kiro)', () => {
  const agyUsage = {
    status: 'ok' as const,
    windows: [{ id: 'gemini-5h', label: 'Gemini · 5h', usedPercent: 4, remainingPercent: 96 }],
    updatedAt: '2026-12-02T17:00:00Z',
  };
  const kiroUsage = {
    status: 'ok' as const,
    plan: 'Kiro Pro',
    windows: [{ id: 'kiro-credits', label: 'Créditos', usedPercent: 25, remainingPercent: 75 }],
    updatedAt: '2026-12-02T17:00:00Z',
  };
  const summary = buildRemoteWindowSummary({
    windowId: 'main',
    workspaceId: null,
    workspaceName: null,
    activePaneId: 'p1',
    panes: {
      p1: { id: 'p1', historyId: 'h1', agent: { provider: 'antigravity' } },
      p2: { id: 'p2', historyId: 'h2', agent: { provider: 'kiro' } },
    },
    ptyIds: { p1: 1, p2: 2 },
    terminalSizes: {},
    gitBranches: {},
    agentUsage: { antigravity: agyUsage },
    paneAgentUsage: { p2: kiroUsage },
  });
  assert.deepEqual(summary.panes[0]?.agent?.usage, agyUsage);
  assert.deepEqual(summary.panes[1]?.agent?.usage, kiroUsage);
});
