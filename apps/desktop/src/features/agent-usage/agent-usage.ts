import type { AgentProvider, AgentState } from '../workspace/agent.ts';

export type AgentUsageStatus =
  'ok' | 'no_allowance' | 'setup_required' | 'interactive_only' | 'unavailable';

export interface AgentUsageWindow {
  id: string;
  label: string;
  usedPercent: number;
  remainingPercent: number;
  resetsAt?: string;
  detail?: string;
}

export interface AgentUsageSnapshot {
  status: AgentUsageStatus;
  plan?: string;
  windows: AgentUsageWindow[];
  note?: string;
  updatedAt: string;
}

export interface ClaudeHookStatus {
  installed: boolean;
  hasUsageFile: boolean;
}

export type UsageTone = 'ok' | 'warn' | 'critical' | 'muted';

export function activeAgentProviders(
  panes: Record<string, { agent?: AgentState | undefined }>,
): AgentProvider[] {
  const seen = new Set<AgentProvider>();
  for (const pane of Object.values(panes)) {
    if (pane.agent?.provider) seen.add(pane.agent.provider);
  }
  return [...seen].sort();
}

function primaryQuotaWindows(snapshot: AgentUsageSnapshot): AgentUsageWindow[] {
  const rateWindows = snapshot.windows.filter((w) => w.id !== 'claude-context');
  return rateWindows.length > 0 ? rateWindows : snapshot.windows;
}

export function usageTone(snapshot: AgentUsageSnapshot | undefined): UsageTone {
  if (!snapshot || snapshot.status !== 'ok' || snapshot.windows.length === 0) return 'muted';
  const relevant = primaryQuotaWindows(snapshot);
  const maxUsed = Math.max(...relevant.map((w) => w.usedPercent));
  if (maxUsed >= 90) return 'critical';
  if (maxUsed >= 75) return 'warn';
  return 'ok';
}

/// Fill of the split's quota ring: the most used rate window, 0–100, or
/// null while unknown.
export function usageRingPercent(snapshot: AgentUsageSnapshot | undefined): number | null {
  if (!snapshot || snapshot.status !== 'ok' || snapshot.windows.length === 0) return null;
  const used = Math.max(...primaryQuotaWindows(snapshot).map((w) => w.usedPercent));
  return Math.min(100, Math.max(0, Math.round(used)));
}

export function formatPercent(value: number): string {
  const rounded = Math.round(value * 10) / 10;
  return Number.isInteger(rounded) ? `${rounded}%` : `${rounded.toFixed(1)}%`;
}

export function formatUsageBadge(snapshot: AgentUsageSnapshot | undefined): string {
  if (!snapshot) return 'Cuota';
  if (snapshot.status === 'setup_required') return 'Cuota · activar';
  if (snapshot.status === 'interactive_only') return 'Cuota';
  if (snapshot.status === 'no_allowance') return 'Sin cuota';
  if (snapshot.status !== 'ok' || snapshot.windows.length === 0) return 'Cuota —';

  const primary = primaryQuotaWindows(snapshot)[0];
  if (!primary) return 'Cuota —';
  return `${Math.round(primary.usedPercent)}% · ${Math.round(primary.remainingPercent)}% libre`;
}

export function formatResetRelative(isoUtc: string | undefined, nowMs = Date.now()): string {
  if (!isoUtc) return '';
  const target = Date.parse(isoUtc);
  if (Number.isNaN(target)) return '';
  const diffSec = Math.floor((target - nowMs) / 1_000);
  if (diffSec <= 0) return 'pronto';
  if (diffSec < 60) return 'en < 1m';
  const totalMins = Math.floor(diffSec / 60);
  const days = Math.floor(totalMins / 1_440);
  const hours = Math.floor((totalMins % 1_440) / 60);
  const mins = totalMins % 60;
  if (days > 0) return hours > 0 ? `en ${days}d ${hours}h` : `en ${days}d`;
  if (hours > 0) return mins > 0 ? `en ${hours}h ${mins}m` : `en ${hours}h`;
  return `en ${mins}m`;
}

export function formatUsageTooltip(
  provider: AgentProvider,
  snapshot: AgentUsageSnapshot | undefined,
  nowMs = Date.now(),
): string {
  if (!snapshot) return `Ver cuota de ${provider}`;
  if (snapshot.status !== 'ok' || snapshot.windows.length === 0) {
    return snapshot.note || `Ver cuota de ${provider}`;
  }
  const lines = snapshot.windows.map((w) => {
    const reset = formatResetRelative(w.resetsAt, nowMs);
    const tail = reset ? ` (renueva ${reset})` : '';
    return `${w.label}: ${formatPercent(w.usedPercent)} usado · ${formatPercent(w.remainingPercent)} libre${tail}`;
  });
  return `${lines.join('\n')}\nClic para ver detalle`;
}

export function stripAnsi(text: string): string {
  let out = '';
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code === 0x1b) {
      const next = text.charCodeAt(i + 1);
      // CSI sequence: ESC [ ... final byte 0x40..0x7E
      if (next === 0x5b) {
        i += 2;
        while (i < text.length) {
          const b = text.charCodeAt(i);
          if (b >= 0x40 && b <= 0x7e) break;
          i += 1;
        }
        continue;
      }
      // OSC sequence: ESC ] ... BEL or ESC \
      if (next === 0x5d) {
        i += 2;
        while (i < text.length) {
          const b = text.charCodeAt(i);
          if (b === 0x07) break;
          if (b === 0x1b && text.charCodeAt(i + 1) === 0x5c) {
            i += 1;
            break;
          }
          i += 1;
        }
        continue;
      }
      i += 1;
      continue;
    }
    out += text[i];
  }
  return out;
}

function roundPct(value: number): number {
  const clamped = Number.isFinite(value) ? Math.min(100, Math.max(0, value)) : 0;
  return Math.round(clamped * 10) / 10;
}

function parseNumber(raw: string | undefined): number | null {
  if (!raw) return null;
  const parsed = Number(raw.replaceAll(',', ''));
  return Number.isFinite(parsed) ? parsed : null;
}

function formatCreditsNumber(n: number): string {
  return Number.isInteger(n) ? String(n) : n.toFixed(1).replace(/\.0$/, '');
}

/**
 * Parses the visible output of Kiro CLI's interactive `/usage` command into a
 * normalized `AgentUsageSnapshot`. Returns `null` when no `/usage` summary is found.
 */
export function parseKiroUsageOutput(
  rawText: string,
  nowIso = new Date().toISOString(),
): AgentUsageSnapshot | null {
  const clean = stripAnsi(rawText).replace(/\r\n?/g, '\n');
  const planMatch =
    /(?:^|\n)\s*(?:plan|tier|subscription)\s*[:|-]\s*([^\n]{2,48})/i.exec(clean) ??
    /(kiro\s+(?:free|pro\+|pro|power|enterprise))/i.exec(clean);
  const plan = planMatch?.[1]?.trim();

  const resetMatch =
    /(?:resets?|renews?|reset\s+date)\s*(?:on|:)?\s*([A-Za-z0-9,.\-/ ]{4,40})/i.exec(clean);
  const resetText = resetMatch?.[1]?.trim();

  // Pattern 1: "Credits used: 125.5 / 500" or "125.5 of 500 credits"
  const slashMatch =
    /(?:credits?\s*(?:used)?\s*[:|-]?\s*)?(\d[\d,]*(?:\.\d+)?)\s*(?:\/|of)\s*(\d[\d,]*(?:\.\d+)?)\s*(?:credits?)?/i.exec(
      clean,
    );
  const hasCreditKeyword = /credit|kiro|usage|overage|tier|subscription/i.test(clean);

  let usedPct: number | null = null;
  let detail: string | undefined;

  if (slashMatch && hasCreditKeyword) {
    const used = parseNumber(slashMatch[1]);
    const total = parseNumber(slashMatch[2]);
    if (used !== null && total !== null && total > 0 && used <= total * 2) {
      usedPct = roundPct((used / total) * 100);
      const remaining = Math.max(0, total - used);
      detail = `${formatCreditsNumber(used)} / ${formatCreditsNumber(total)} créditos (${formatCreditsNumber(remaining)} restantes)`;
    }
  }

  // Pattern 2: separate "Used: X" and "Remaining: Y"
  if (usedPct === null && hasCreditKeyword) {
    const usedMatch = /used\s*[:|-]\s*(\d[\d,]*(?:\.\d+)?)\s*(?:credits?)?/i.exec(clean);
    const remMatch = /remaining\s*[:|-]\s*(\d[\d,]*(?:\.\d+)?)\s*(?:credits?)?/i.exec(clean);
    const used = parseNumber(usedMatch?.[1]);
    const remaining = parseNumber(remMatch?.[1]);
    if (used !== null && remaining !== null && used + remaining > 0) {
      const total = used + remaining;
      usedPct = roundPct((used / total) * 100);
      detail = `${formatCreditsNumber(used)} / ${formatCreditsNumber(total)} créditos (${formatCreditsNumber(remaining)} restantes)`;
    }
  }

  // Pattern 3: explicit percentage alongside Kiro/credits keywords
  if (usedPct === null && hasCreditKeyword) {
    const pctUsed = /(\d+(?:\.\d+)?)%\s*used/i.exec(clean);
    const pctRem = /(\d+(?:\.\d+)?)%\s*(?:remaining|left)/i.exec(clean);
    const u = parseNumber(pctUsed?.[1]);
    const r = parseNumber(pctRem?.[1]);
    if (u !== null) usedPct = roundPct(u);
    else if (r !== null) usedPct = roundPct(100 - r);
  }

  if (usedPct === null) return null;

  const remainingPct = roundPct(100 - usedPct);
  return {
    status: 'ok',
    ...(plan ? { plan: plan.slice(0, 64) } : {}),
    windows: [
      {
        id: 'kiro-credits',
        label: 'Créditos',
        usedPercent: usedPct,
        remainingPercent: remainingPct,
        ...(detail ? { detail: detail.slice(0, 96) } : {}),
      },
    ],
    ...(resetText ? { note: `Renueva: ${resetText}`.slice(0, 200) } : {}),
    updatedAt: nowIso,
  };
}

export function sameUsageSnapshots(
  a: Record<string, AgentUsageSnapshot>,
  b: Record<string, AgentUsageSnapshot>,
): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}
