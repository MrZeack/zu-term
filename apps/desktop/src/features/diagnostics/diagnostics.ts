// Pure helpers for the diagnostic log: what a frozen window leaves behind so
// the cause can be found afterwards. Never records terminal content.

export type LogLevel = 'error' | 'warn' | 'info';

export const MAX_LOG_MESSAGE_CHARS = 4000;
/// Output written to xterm but not yet parsed; past this a pane is flooding.
export const BACKLOG_WARN_BYTES = 8 * 1024 * 1024;

function describeValue(value: unknown): string {
  if (value instanceof Error) return value.stack || `${value.name}: ${value.message}`;
  if (typeof value === 'string') return value;
  if (value === null || typeof value !== 'object') return String(value);
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

export function describeLogArgs(args: readonly unknown[]): string {
  const text = args.map(describeValue).join(' ');
  return text.length > MAX_LOG_MESSAGE_CHARS ? `${text.slice(0, MAX_LOG_MESSAGE_CHARS)}…` : text;
}

export interface LagMonitorOptions {
  intervalMs: number;
  thresholdMs: number;
  now: () => number;
  isVisible: () => boolean;
  onLag: (lagMs: number) => void;
}

/// A timer that fires late means the page's main thread was blocked. Hidden
/// pages are skipped: the system throttles their timers on purpose.
export function createLagMonitor(options: LagMonitorOptions) {
  let last = options.now();
  return {
    intervalMs: options.intervalMs,
    start() {
      last = options.now();
    },
    tick() {
      const now = options.now();
      const lag = now - last - options.intervalMs;
      last = now;
      if (options.isVisible() && lag >= options.thresholdMs) options.onLag(lag);
    },
  };
}

export interface PaneBacklog {
  paneId: string;
  pendingBytes: number;
}

export function createOutputBacklog(warnBytes = BACKLOG_WARN_BYTES) {
  const pending = new Map<string, { bytes: number; warned: boolean }>();
  return {
    /// Returns true when the pane just crossed the warning threshold.
    add(paneId: string, bytes: number): boolean {
      const entry = pending.get(paneId) ?? { bytes: 0, warned: false };
      entry.bytes += bytes;
      pending.set(paneId, entry);
      if (entry.warned || entry.bytes < warnBytes) return false;
      entry.warned = true;
      return true;
    },
    done(paneId: string, bytes: number) {
      const entry = pending.get(paneId);
      if (!entry) return;
      entry.bytes = Math.max(0, entry.bytes - bytes);
      if (entry.bytes === 0) entry.warned = false;
    },
    remove(paneId: string) {
      pending.delete(paneId);
    },
    top(limit: number): PaneBacklog[] {
      return [...pending]
        .filter(([, entry]) => entry.bytes > 0)
        .map(([paneId, entry]) => ({ paneId, pendingBytes: entry.bytes }))
        .sort((a, b) => b.pendingBytes - a.pendingBytes)
        .slice(0, limit);
    },
  };
}

export function formatBacklog(panes: readonly PaneBacklog[]): string {
  if (panes.length === 0) return 'sin salida pendiente';
  return panes
    .map(({ paneId, pendingBytes }) => {
      const size =
        pendingBytes >= 1024 * 1024
          ? `${(pendingBytes / (1024 * 1024)).toFixed(1)} MiB`
          : `${Math.ceil(pendingBytes / 1024)} KiB`;
      return `${paneId}: ${size} pendientes`;
    })
    .join(', ');
}

export interface LogLimiterOptions {
  maxPerWindow: number;
  windowMs: number;
  now: () => number;
}

/// Caps entries per time window so an error inside a loop cannot flood the
/// log; the next admitted entry reports how many were dropped.
export function createLogLimiter(options: LogLimiterOptions) {
  let windowStart = options.now();
  let count = 0;
  let dropped = 0;
  return {
    admit(): { admit: boolean; dropped: number } {
      const now = options.now();
      if (now - windowStart >= options.windowMs) {
        windowStart = now;
        count = 0;
      }
      if (count >= options.maxPerWindow) {
        dropped += 1;
        return { admit: false, dropped: 0 };
      }
      count += 1;
      const reported = dropped;
      dropped = 0;
      return { admit: true, dropped: reported };
    },
  };
}
