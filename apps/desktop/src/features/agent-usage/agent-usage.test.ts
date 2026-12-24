import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  activeAgentProviders,
  formatResetRelative,
  formatUsageBadge,
  parseKiroUsageOutput,
  usageRingPercent,
  usageTone,
  type AgentUsageSnapshot,
} from './agent-usage.ts';

test('activeAgentProviders devuelve proveedores únicos ordenados de los splits con agente', () => {
  const providers = activeAgentProviders({
    p1: { agent: { provider: 'claude' } },
    p2: { agent: { provider: 'codex', sessionId: 's1' } },
    p3: { agent: { provider: 'claude' } },
    p4: {},
  });
  assert.deepEqual(providers, ['claude', 'codex']);
});

test('formatUsageBadge y usageTone muestran usado/restante y severidad por consumo', () => {
  const ok: AgentUsageSnapshot = {
    status: 'ok',
    windows: [
      { id: 'w1', label: 'Gemini · 5h', usedPercent: 4.1, remainingPercent: 95.9 },
      { id: 'w2', label: 'Gemini · 7d', usedPercent: 6, remainingPercent: 94 },
    ],
    updatedAt: '2026-12-02T17:00:00Z',
  };
  assert.equal(formatUsageBadge(ok), '4% · 96% libre');
  assert.equal(usageTone(ok), 'ok');

  const warn: AgentUsageSnapshot = {
    status: 'ok',
    windows: [{ id: 'w1', label: '5h', usedPercent: 80, remainingPercent: 20 }],
    updatedAt: '2026-12-02T17:00:00Z',
  };
  assert.equal(usageTone(warn), 'warn');

  const critical: AgentUsageSnapshot = {
    status: 'ok',
    windows: [{ id: 'w1', label: '5h', usedPercent: 94, remainingPercent: 6 }],
    updatedAt: '2026-12-02T17:00:00Z',
  };
  assert.equal(usageTone(critical), 'critical');

  // Context window alone should not trigger critical rate-limit alarm when 5h/7d exist.
  const contextOnlyHigh: AgentUsageSnapshot = {
    status: 'ok',
    windows: [
      { id: 'claude-5h', label: '5h', usedPercent: 20, remainingPercent: 80 },
      { id: 'claude-context', label: 'Contexto', usedPercent: 92, remainingPercent: 8 },
    ],
    updatedAt: '2026-12-02T17:00:00Z',
  };
  assert.equal(usageTone(contextOnlyHigh), 'ok');

  assert.equal(
    formatUsageBadge({ status: 'setup_required', windows: [], updatedAt: '2026-12-02T17:00:00Z' }),
    'Cuota · activar',
  );
  assert.equal(
    formatUsageBadge({
      status: 'interactive_only',
      windows: [],
      updatedAt: '2026-12-02T17:00:00Z',
    }),
    'Cuota',
  );
  assert.equal(
    formatUsageBadge({ status: 'no_allowance', windows: [], updatedAt: '2026-12-02T17:00:00Z' }),
    'Sin cuota',
  );
});

test('formatResetRelative formatea tiempos relativos claros en español', () => {
  const now = Date.parse('2026-12-02T17:00:00Z');
  assert.equal(formatResetRelative('2026-12-02T21:58:00Z', now), 'en 4h 58m');
  assert.equal(formatResetRelative('2026-12-08T07:00:00Z', now), 'en 5d 14h');
  assert.equal(formatResetRelative('2026-12-02T17:12:00Z', now), 'en 12m');
  assert.equal(formatResetRelative('2026-12-02T16:59:00Z', now), 'pronto');
  assert.equal(formatResetRelative('not-a-date', now), '');
});

test('parseKiroUsageOutput extrae créditos usados, restantes, plan y fecha de reset de /usage', () => {
  const sample = `
\x1b[1mKiro Usage\x1b[0m
Plan: Kiro Pro
Credits used: 125.5 / 500 credits (25.1%)
Remaining: 374.5 credits
Resets on Jan 1, 2027
`;
  const parsed = parseKiroUsageOutput(sample, '2026-12-02T17:00:00Z');
  assert.ok(parsed);
  assert.equal(parsed.status, 'ok');
  assert.equal(parsed.plan, 'Kiro Pro');
  assert.equal(parsed.windows.length, 1);
  assert.equal(parsed.windows[0]?.label, 'Créditos');
  assert.equal(parsed.windows[0]?.usedPercent, 25.1);
  assert.equal(parsed.windows[0]?.remainingPercent, 74.9);
  assert.match(parsed.windows[0]?.detail ?? '', /125\.5.*500/);
  assert.match(parsed.note ?? '', /Jan 1, 2027/);

  // Format with separate Used & Remaining numbers (without slash total).
  const alt = `
Subscription: Kiro Pro+
Used: 200 credits
Remaining: 800 credits
`;
  const parsedAlt = parseKiroUsageOutput(alt, '2026-12-02T17:00:00Z');
  assert.ok(parsedAlt);
  assert.equal(parsedAlt.windows[0]?.usedPercent, 20);
  assert.equal(parsedAlt.windows[0]?.remainingPercent, 80);

  // Unrelated terminal text returns null.
  assert.equal(
    parseKiroUsageOutput('ls -la\nREADME.md\npackage.json\n', '2026-12-02T17:00:00Z'),
    null,
  );
});

test('el anillo de cuota muestra el mayor consumo de límite, sin contar el contexto', () => {
  const at = '2026-12-02T17:00:00Z';
  assert.equal(
    usageRingPercent({
      status: 'ok',
      windows: [
        { id: 'claude-5h', label: '5h', usedPercent: 20.4, remainingPercent: 79.6 },
        { id: 'claude-7d', label: '7d', usedPercent: 63, remainingPercent: 37 },
        { id: 'claude-context', label: 'Contexto', usedPercent: 92, remainingPercent: 8 },
      ],
      updatedAt: at,
    }),
    63,
  );
  assert.equal(
    usageRingPercent({
      status: 'ok',
      windows: [{ id: 'w', label: 'w', usedPercent: 140, remainingPercent: 0 }],
      updatedAt: at,
    }),
    100,
  );
  assert.equal(usageRingPercent(undefined), null);
  assert.equal(usageRingPercent({ status: 'setup_required', windows: [], updatedAt: at }), null);
  assert.equal(usageRingPercent({ status: 'ok', windows: [], updatedAt: at }), null);
});
