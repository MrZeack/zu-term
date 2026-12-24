import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  AGENT_TURN_EVENT,
  DEFAULT_TELEGRAM_STATUS,
  paneIdForPty,
  telegramIndicator,
  turnInput,
  type TelegramStatus,
} from './telegram.ts';

const linked: TelegramStatus = {
  ...DEFAULT_TELEGRAM_STATUS,
  configured: true,
  bot: 'zu_bot',
  linked: true,
  chatName: '@ana_dev',
  enabled: true,
  claudeHook: true,
  antigravityHook: false,
};

test('turnInput only reports the agent that runs in the pane', () => {
  const pane = { cwd: '/Users/me/code/api', agent: { provider: 'claude' as const } };
  assert.deepEqual(turnInput('p1', pane, 'zu-term', 'claude'), {
    agent: 'claude',
    paneKey: 'p1',
    workspace: 'zu-term',
    place: 'api',
  });
  assert.equal(turnInput('p1', pane, 'zu-term', 'codex'), undefined);
  assert.equal(turnInput('p1', { cwd: '/tmp' }, undefined, 'claude'), undefined);
});

test('turnInput names the place by the pane name or folder, never the terminal title', () => {
  const agent = { provider: 'kiro' as const };
  assert.equal(
    turnInput(
      'p',
      { name: 'backend', cwd: '/x/api', terminalTitle: 'secreto', agent },
      undefined,
      'kiro',
    )?.place,
    'backend',
  );
  assert.equal(turnInput('p', { terminalTitle: 'secreto', agent }, null, 'kiro')?.place, 'shell');
  assert.equal(turnInput('p', { cwd: '/', agent }, null, 'kiro')?.workspace, null);
});

test('telegramIndicator tells whether notices will arrive', () => {
  assert.equal(telegramIndicator(DEFAULT_TELEGRAM_STATUS).tone, 'muted');
  assert.match(telegramIndicator({ ...linked, linked: false, enabled: false }).tooltip, /vincula/i);
  assert.equal(telegramIndicator({ ...linked, enabled: false }).label, 'TELEGRAM · apagado');
  assert.equal(telegramIndicator(linked).tone, 'ok');
  assert.equal(
    telegramIndicator({ ...linked, claudeHook: false, antigravityHook: true }).tone,
    'ok',
  );
  assert.equal(telegramIndicator({ ...linked, antigravityHook: true }).tone, 'ok');
  const noHook = telegramIndicator({ ...linked, claudeHook: false, antigravityHook: false });
  assert.equal(noHook.tone, 'warning');
  assert.match(noHook.tooltip, /hook/);
  assert.equal(telegramIndicator({ ...linked, loadError: 'roto' }).tone, 'warning');
});

test('paneIdForPty resolves the pane id owning a PTY and defines the turn event', () => {
  assert.equal(AGENT_TURN_EVENT, 'zu-term://agent-turn');
  assert.equal(paneIdForPty({ p1: 7, p2: 12 }, 12), 'p2');
  assert.equal(paneIdForPty({ p1: 7 }, 99), undefined);
});
