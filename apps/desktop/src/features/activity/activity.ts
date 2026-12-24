// Commands run in each split (by agents or the user), as logged by the
// backend: masked text, origin and risk.

export const ALERT_EVENT = 'zu-term://command-alert';

export type Severity = 'warn' | 'high' | 'critical';

export interface Risk {
  severity: Severity;
  rule: string;
  reason: string;
}

export interface ActivityItem {
  id: number;
  ts: string;
  source: 'shell' | 'process';
  exact: boolean;
  pty: number | null;
  agent: string | null;
  pid: number;
  ppid: number;
  cwd: string | null;
  command: string;
  redacted: number;
  risk: Risk | null;
  /// Why a command that would be flagged is accepted.
  allowed?: string | null;
  /// Zu Term terminated the process (forbidden, e.g. `security -i`).
  blocked?: boolean;
}

export interface PaneAlert {
  severity: Exclude<Severity, 'warn'>;
  count: number;
  reason: string;
  command: string;
}

const LABELS: Record<Severity, string> = { warn: 'Aviso', high: 'Peligroso', critical: 'Crítico' };
const RANK: Record<Severity, number> = { warn: 0, high: 1, critical: 2 };

export function severityLabel(severity: Severity): string {
  return LABELS[severity];
}

const ALLOWED_LABELS: Record<string, string> = {
  'own-credential': 'el agente lee su propia sesión',
  allowlist: 'en tu lista de permitidos',
};

export function allowedLabel(allowed: string | null | undefined): string | null {
  if (!allowed) return null;
  return `Permitido · ${ALLOWED_LABELS[allowed] ?? allowed}`;
}

/// What the user accepted: one rule (or the model's verdict on one exact
/// command), optionally only for an agent, a folder and its subfolders, or
/// an exact command.
export interface AllowEntry {
  id: number;
  rule: string;
  agent?: string;
  cwd?: string;
  command?: string;
  reason?: string;
  created: string;
}

export interface AllowInput {
  rule: string;
  agent: string | null;
  cwd: string | null;
  command: string | null;
  reason: string | null;
}

export interface AllowScope {
  agent: boolean;
  folder: boolean;
  exact: boolean;
}

export const MODEL_RULE = 'model';
/// Rule of the processes Zu Term terminates: never allowed.
export const BLOCKED_RULE = 'keychain-interactive';

export function canAllow(item: ActivityItem): boolean {
  return item.risk !== null && !item.blocked && item.risk.rule !== BLOCKED_RULE;
}

/// Entry that accepts this item's risk within `scope`; the model's verdict
/// is only ever accepted for the exact command.
export function allowInputFor(item: ActivityItem, scope: AllowScope): AllowInput | null {
  if (!item.risk) return null;
  const exact = scope.exact || item.risk.rule === MODEL_RULE;
  return {
    rule: item.risk.rule,
    agent: scope.agent ? item.agent : null,
    cwd: scope.folder ? item.cwd : null,
    command: exact ? item.command : null,
    reason: item.risk.reason,
  };
}

export function describeAllowEntry(entry: AllowEntry): string {
  return [
    entry.rule === MODEL_RULE ? 'Veredicto del modelo' : `Regla ${entry.rule}`,
    entry.agent ? `agente ${entry.agent}` : 'cualquier agente',
    entry.cwd ? `en ${entry.cwd} y subcarpetas` : 'cualquier carpeta',
    ...(entry.command ? ['solo este comando'] : []),
  ].join(' · ');
}

/// Items of one split (`ptyId`) or of the whole window (`null`), newest
/// first; a split without a terminal yet (`undefined`) has none.
export function itemsForPane(
  items: readonly ActivityItem[],
  ptyId: number | null | undefined,
  onlyRisky: boolean,
): ActivityItem[] {
  if (ptyId === undefined) return [];
  return items
    .filter((item) => (ptyId === null || item.pty === ptyId) && (!onlyRisky || item.risk !== null))
    .sort((a, b) => b.id - a.id);
}

export interface ActivitySummary {
  critical: number;
  high: number;
  warn: number;
  allowed: number;
  total: number;
}

export function summarizeActivity(items: readonly ActivityItem[]): ActivitySummary {
  const summary: ActivitySummary = { critical: 0, high: 0, warn: 0, allowed: 0, total: 0 };
  for (const item of items) {
    summary.total += 1;
    if (item.risk) summary[item.risk.severity] += 1;
    else if (item.allowed) summary.allowed += 1;
  }
  return summary;
}

export interface CommandsIndicator {
  tone: 'muted' | 'high' | 'critical';
  label: string;
  tooltip: string;
}

/// Status bar entry: alerts not yet reviewed across the window's splits.
export function commandsIndicator(alerts: readonly (PaneAlert | undefined)[]): CommandsIndicator {
  const pending = alerts.filter((alert): alert is PaneAlert => alert !== undefined);
  const count = pending.reduce((sum, alert) => sum + alert.count, 0);
  if (count === 0) {
    return {
      tone: 'muted',
      label: 'COMANDOS',
      tooltip: 'Resumen de los comandos de esta ventana (peligrosos y avisos).',
    };
  }
  const critical = pending.some((alert) => alert.severity === 'critical');
  return {
    tone: critical ? 'critical' : 'high',
    label: `COMANDOS ⚠ ${count}`,
    tooltip: `${count} ${count === 1 ? 'comando peligroso sin revisar' : 'comandos peligrosos sin revisar'}. Clic para ver el resumen.`,
  };
}

/// Label/value rows shown when a command is expanded.
export function activityDetails(
  item: ActivityItem,
  paneTitle: string | undefined,
): [string, string][] {
  const risk = item.risk
    ? `${severityLabel(item.risk.severity)} · ${item.risk.reason}${
        item.risk.rule === 'model' ? '' : ` (regla ${item.risk.rule})`
      }`
    : (allowedLabel(item.allowed) ?? 'Sin riesgo detectado');
  const rows: [string, string][] = [['Riesgo', risk]];
  if (item.blocked) rows.push(['Acción', 'Zu Term terminó el proceso']);
  if (paneTitle) rows.push(['Split', paneTitle]);
  if (item.agent) rows.push(['Agente', item.agent]);
  if (item.cwd) rows.push(['Carpeta', item.cwd]);
  rows.push([
    'Origen',
    item.exact ? 'Texto exacto del hook de shell' : 'Detectado por escaneo de procesos',
  ]);
  rows.push(['Proceso', `PID ${item.pid} · padre ${item.ppid}`]);
  if (item.redacted > 0) rows.push(['Secretos', `${item.redacted} censurados`]);
  return rows;
}

export interface PaneGuard {
  tone: 'idle' | 'high' | 'critical';
  count: number;
  tooltip: string;
  ariaLabel: string;
}

/// The always-visible shield in each split header.
export function paneGuard(alert: PaneAlert | undefined): PaneGuard {
  if (!alert) {
    return {
      tone: 'idle',
      count: 0,
      tooltip: 'Vigilante: sin alertas en este split. Clic para ver sus comandos.',
      ariaLabel: 'Comandos del split',
    };
  }
  const times = alert.count === 1 ? '1 comando riesgoso' : `${alert.count} comandos riesgosos`;
  return {
    tone: alert.severity,
    count: alert.count,
    tooltip: `${severityLabel(alert.severity)}: ${alert.reason}\n${alert.command}\n${times} · Clic para ver los comandos`,
    ariaLabel: `${times}. Ver los comandos del split`,
  };
}

/// Adds an alert to a split's badge; the badge keeps the worst severity.
export function mergeAlert(previous: PaneAlert | undefined, item: ActivityItem): PaneAlert {
  const severity = item.risk?.severity === 'critical' ? 'critical' : 'high';
  const worse = !previous || RANK[severity] >= RANK[previous.severity];
  return {
    severity: worse ? severity : previous.severity,
    count: (previous?.count ?? 0) + 1,
    reason: worse ? (item.risk?.reason ?? '') : previous.reason,
    command: worse ? item.command : previous.command,
  };
}

/// Push notifications pass through the relay and the push service: they
/// say what happened, never the command itself.
export function alertPushMessage(item: ActivityItem): string {
  const level = item.risk ? severityLabel(item.risk.severity) : 'Aviso';
  const who = item.agent ? ` de ${item.agent}` : '';
  return `${level}: comando${who} marcado como peligroso. Revísalo en Zu Term.`;
}

export function formatActivityTime(ts: string): string {
  const date = new Date(ts);
  if (Number.isNaN(date.getTime())) return '—';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}
