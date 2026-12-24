import { invoke } from '@tauri-apps/api/core';
import {
  createLagMonitor,
  createLogLimiter,
  createOutputBacklog,
  describeLogArgs,
  formatBacklog,
  type LogLevel,
} from './diagnostics.ts';

const HEARTBEAT_INTERVAL_MS = 2000;
const LAG_CHECK_INTERVAL_MS = 1000;
const LAG_THRESHOLD_MS = 2000;

/// Output bytes per pane handed to xterm and not yet parsed.
export const outputBacklog = createOutputBacklog();

const limiter = createLogLimiter({ maxPerWindow: 60, windowMs: 60_000, now: () => Date.now() });

/// Sends an entry to the backend log; failures are ignored (never logged to
/// the console, which would loop back here).
export function logDiagnostic(level: LogLevel, source: string, message: string): void {
  const { admit, dropped } = limiter.admit();
  if (!admit) return;
  const text = dropped > 0 ? `${message} (${dropped} entradas previas descartadas)` : message;
  invoke('diag_log', { level, source, message: text }).catch(() => {});
}

/// Tells the backend this page is alive; it also answers a close request.
export function sendHeartbeat(): void {
  invoke('diag_heartbeat', { visible: document.visibilityState === 'visible' }).catch(() => {});
}

export const diagnosticsClient = {
  openLog: () => invoke<void>('diag_open_log'),
};

/// Records uncaught errors, console errors/warnings and main-thread stalls,
/// and keeps the backend watchdog informed. Returns the uninstaller.
export function installDiagnostics(): () => void {
  const onError = (event: ErrorEvent) => {
    const where = event.filename ? ` (${event.filename}:${event.lineno}:${event.colno})` : '';
    logDiagnostic('error', 'webview', `${describeLogArgs([event.error ?? event.message])}${where}`);
  };
  const onRejection = (event: PromiseRejectionEvent) => {
    logDiagnostic('error', 'webview', `promesa rechazada: ${describeLogArgs([event.reason])}`);
  };
  // Wraps (never calls) console.warn: warnings from xterm or Vue go to the log.
  /* eslint-disable no-console */
  const originalError = console.error;
  const originalWarn = console.warn;
  console.error = (...args: unknown[]) => {
    originalError.apply(console, args);
    logDiagnostic('error', 'console', describeLogArgs(args));
  };
  console.warn = (...args: unknown[]) => {
    originalWarn.apply(console, args);
    logDiagnostic('warn', 'console', describeLogArgs(args));
  };
  /* eslint-enable no-console */

  const monitor = createLagMonitor({
    intervalMs: LAG_CHECK_INTERVAL_MS,
    thresholdMs: LAG_THRESHOLD_MS,
    now: () => performance.now(),
    isVisible: () => document.visibilityState === 'visible',
    onLag: (lagMs) =>
      logDiagnostic(
        'warn',
        'event-loop',
        `hilo principal bloqueado ${Math.round(lagMs)} ms; ${formatBacklog(outputBacklog.top(3))}`,
      ),
  });
  const onVisibility = () => {
    monitor.start();
    sendHeartbeat();
  };

  window.addEventListener('error', onError);
  window.addEventListener('unhandledrejection', onRejection);
  document.addEventListener('visibilitychange', onVisibility);
  const lagTimer = window.setInterval(() => monitor.tick(), LAG_CHECK_INTERVAL_MS);
  const heartbeatTimer = window.setInterval(sendHeartbeat, HEARTBEAT_INTERVAL_MS);
  sendHeartbeat();
  logDiagnostic('info', 'webview', 'página cargada');

  return () => {
    window.removeEventListener('error', onError);
    window.removeEventListener('unhandledrejection', onRejection);
    document.removeEventListener('visibilitychange', onVisibility);
    window.clearInterval(lagTimer);
    window.clearInterval(heartbeatTimer);
    console.error = originalError;
    // eslint-disable-next-line no-console
    console.warn = originalWarn;
  };
}
