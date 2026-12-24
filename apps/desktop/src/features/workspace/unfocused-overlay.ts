import { APP_NAME } from '../../core/brand.ts';
import { shortPath } from '../pane-header/pane-title.ts';

export const SYSTEM_OVERLAY_EVENT = 'zu-term://system-overlay';
export const POINTER_AWAY_DELAY_MS = 2_000;
export const POINTER_AWAY_TYPING_GRACE_MS = 3_000;

const MODIFIER_KEYS = new Set(['Control', 'Meta', 'Alt', 'Shift', 'CapsLock']);

export interface WorkspaceOverlaySignals {
  enabled?: boolean | undefined;
  focused: boolean;
  pageHidden?: boolean | undefined;
  systemOverlayActive?: boolean | undefined;
  pointerAwayIdle?: boolean | undefined;
}

export interface UnfocusedWorkspaceInput extends WorkspaceOverlaySignals {
  workspaceName?: string | null | undefined;
  workspaceDirty: boolean;
  paneCount: number;
  activePaneName?: string | undefined;
  activePaneCwd?: string | undefined;
  home?: string | undefined;
  attentionCount?: number | undefined;
}

export interface UnfocusedWorkspaceDisplay {
  visible: boolean;
  kicker: 'WORKSPACE' | 'SIN WORKSPACE';
  title: string;
  subtitle: string;
  dirty: boolean;
  attentionLabel: string | null;
}

export interface OverlayActivityTimers<Handle = ReturnType<typeof globalThis.setTimeout>> {
  setTimeout: (callback: () => void, ms: number) => Handle;
  clearTimeout: (id: Handle) => void;
}

export interface OverlayActivityTrackerOptions<Handle = ReturnType<typeof globalThis.setTimeout>> {
  onChange: (pointerAwayIdle: boolean) => void;
  delayMs?: number;
  typingGraceMs?: number;
  timers?: OverlayActivityTimers<Handle>;
}

const defaultTimers: OverlayActivityTimers<ReturnType<typeof globalThis.setTimeout>> = {
  setTimeout: (callback, ms) => globalThis.setTimeout(callback, ms),
  clearTimeout: (id) => globalThis.clearTimeout(id),
};

export function shouldShowWorkspaceOverlay(signals: WorkspaceOverlaySignals): boolean {
  if (signals.enabled === false) return false;
  return (
    !signals.focused ||
    Boolean(signals.pageHidden) ||
    Boolean(signals.systemOverlayActive) ||
    Boolean(signals.pointerAwayIdle)
  );
}

/**
 * Tracks when the cursor leaves a focused window without typing so the
 * workspace overlay can appear even while the OS still keeps focus here.
 */
export function createOverlayActivityTracker<Handle = ReturnType<typeof globalThis.setTimeout>>(
  options: OverlayActivityTrackerOptions<Handle>,
) {
  const delayMs = options.delayMs ?? POINTER_AWAY_DELAY_MS;
  const typingGraceMs = options.typingGraceMs ?? POINTER_AWAY_TYPING_GRACE_MS;
  const activeTimers = (options.timers ?? defaultTimers) as OverlayActivityTimers<Handle>;

  let enabled = true;
  let focused = true;
  let pointerInside = true;
  let idle = false;
  let timer: Handle | undefined;
  let disposed = false;

  function clearTimer() {
    if (timer === undefined) return;
    activeTimers.clearTimeout(timer);
    timer = undefined;
  }

  function emit(next: boolean) {
    if (disposed || next === idle) return;
    idle = next;
    options.onChange(next);
  }

  function schedule(ms: number) {
    clearTimer();
    if (disposed || !enabled || !focused || pointerInside) return;
    timer = activeTimers.setTimeout(() => {
      timer = undefined;
      if (!disposed && enabled && focused && !pointerInside) emit(true);
    }, ms);
  }

  return {
    onPointerInside() {
      pointerInside = true;
      clearTimer();
      emit(false);
    },
    onPointerLeave() {
      if (!enabled) return;
      const wasInside = pointerInside;
      pointerInside = false;
      if (focused && !idle && (wasInside || timer === undefined)) {
        schedule(delayMs);
      }
    },
    onKeyActivity(key: string) {
      if (!enabled || MODIFIER_KEYS.has(key) || !focused || pointerInside) return;
      emit(false);
      schedule(typingGraceMs);
    },
    setFocused(nextFocused: boolean) {
      focused = nextFocused;
      clearTimer();
      if (nextFocused) pointerInside = true;
      emit(false);
    },
    setEnabled(nextEnabled: boolean) {
      enabled = nextEnabled;
      clearTimer();
      if (nextEnabled) pointerInside = true;
      emit(false);
    },
    dispose() {
      disposed = true;
      clearTimer();
    },
  };
}

function cwdBasename(cwd: string | undefined): string {
  if (!cwd) return '';
  return cwd.split('/').filter(Boolean).pop() ?? '';
}

function formatSplitCount(paneCount: number): string {
  return paneCount === 1 ? '1 split' : `${paneCount} splits`;
}

function formatAttentionLabel(count: number | undefined): string | null {
  if (!count || count <= 0) return null;
  return count === 1 ? '1 split con actividad' : `${count} splits con actividad`;
}

export function buildUnfocusedWorkspaceDisplay(
  input: UnfocusedWorkspaceInput,
): UnfocusedWorkspaceDisplay {
  const workspaceName = input.workspaceName?.trim() ?? '';
  const hasWorkspace = workspaceName.length > 0;
  const fallbackTitle =
    input.activePaneName?.trim() || cwdBasename(input.activePaneCwd) || APP_NAME;
  const shortCwd = shortPath(input.activePaneCwd, input.home, 64);
  const splits = formatSplitCount(input.paneCount);

  return {
    visible: shouldShowWorkspaceOverlay(input),
    kicker: hasWorkspace ? 'WORKSPACE' : 'SIN WORKSPACE',
    title: hasWorkspace ? workspaceName : fallbackTitle,
    subtitle: shortCwd ? `${splits} · ${shortCwd}` : splits,
    dirty: hasWorkspace && input.workspaceDirty,
    attentionLabel: formatAttentionLabel(input.attentionCount),
  };
}
