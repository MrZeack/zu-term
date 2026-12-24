<script setup lang="ts">
import { homeDir } from '@tauri-apps/api/path';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { listen as tauriListen, type UnlistenFn } from '@tauri-apps/api/event';
import { readText, writeText } from '@tauri-apps/plugin-clipboard-manager';
import { ask } from '@tauri-apps/plugin-dialog';
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useErrorStore, useLayoutStore, useWorkspaceOperationStore } from './core/app-stores.ts';
import { UI_DENSITY } from './core/ui-density.ts';
import ActivityDialog from './features/activity/ActivityDialog.vue';
import { activityClient } from './features/activity/activity-client.ts';
import {
  alertPushMessage,
  itemsForPane,
  type ActivityItem,
  type AllowEntry,
  type AllowInput,
} from './features/activity/activity.ts';
import AgentUsageDialog from './features/agent-usage/AgentUsageDialog.vue';
import { agentUsageClient } from './features/agent-usage/agent-usage-client.ts';
import {
  activeAgentProviders,
  parseKiroUsageOutput,
  sameUsageSnapshots,
  type AgentUsageSnapshot,
  type ClaudeHookStatus,
} from './features/agent-usage/agent-usage.ts';
import type { AgentProvider } from './features/workspace/agent.ts';
import {
  configClient,
  TELEMETRY_CHANGED_EVENT,
  WORKSPACE_OVERLAY_CHANGED_EVENT,
  WORKSPACES_UPDATED_EVENT,
} from './features/config/config-client.ts';
import { createConfigFile, parseConfigFile } from './features/config/config.ts';
import { paneMenuItems } from './features/context-menu/menu-items.ts';
import { showPaneMenu } from './features/context-menu/pane-menu.ts';
import type { ContextMenuPosition } from './features/context-menu/position.ts';
import ErrorArea from './features/errors/ErrorArea.vue';
import { filesClient } from './features/files/files-client.ts';
import { handoffMap, sameHandoffMap } from './features/files/files-view.ts';
import { gitClient } from './features/git/git-client.ts';
import { gitBranchMap, sameGitBranches, type GitDirectoryInfo } from './features/git/git.ts';
import LayoutView from './features/layout/LayoutView.vue';
import {
  createPaneActions,
  formatClosePaneConfirmation,
  listActivePaneWork,
} from './features/pane-actions/pane-actions.ts';
import { paneTitle, shortPath } from './features/pane-header/pane-title.ts';
import { createVisibilityPoller } from './features/polling/window-polling.ts';
import RemoteDialog from './features/remote/RemoteDialog.vue';
import { remoteClient, REMOTE_STATUS_EVENT } from './features/remote/remote-client.ts';
import {
  buildRemoteWindowSummary,
  DEFAULT_REMOTE_STATUS,
  sameRemoteWindowSummary,
  type RemoteStatus,
  type RemoteWindowSummary,
} from './features/remote/remote.ts';
import {
  fontZoomAction,
  hasOpenModalDialog,
  isCloseWindowShortcut,
  isQuitShortcut,
  navigationShortcutAction,
  shortcutAction,
} from './features/shortcuts/shortcuts.ts';
import StatusBar from './features/status/StatusBar.vue';
import { runProcessesClient } from './features/status/run-processes-client.ts';
import {
  sameRunProcesses,
  splitDirectories,
  type RunProcessInfo,
} from './features/status/run-processes.ts';
import type { StatusPane } from './features/status/status.ts';
import { initialCwd, localHostname } from './features/terminal/pty-client.ts';
import {
  clampFontSize,
  DEFAULT_TERMINAL_FONT_ID,
  DEFAULT_TERMINAL_FONT_SIZE,
  type TerminalFontId,
} from './features/terminal/terminal-font.ts';
import { terminals } from './features/terminal/terminal-registry.ts';
import {
  THEME_CHANGE_EVENT,
  loadTheme,
  nextTheme,
  type ThemeName,
} from './features/theme/theme.ts';
import AppToolbar from './features/toolbar/AppToolbar.vue';
import {
  splitToolbarActions,
  type SplitToolbarAction,
} from './features/toolbar/toolbar-actions.ts';
import CloseConfirmDialog from './features/workspace/CloseConfirmDialog.vue';
import WorkspaceNameDialog from './features/workspace/WorkspaceNameDialog.vue';
import { createWorkspaceController } from './features/workspace/workspace-controller.ts';
import { workspaceLockClient } from './features/workspace/workspace-lock-client.ts';
import { diagnosticsClient, sendHeartbeat } from './features/diagnostics/install-diagnostics.ts';
import ClassifierDialog from './features/command-classifier/ClassifierDialog.vue';
import { classifierClient } from './features/command-classifier/classifier-client.ts';
import {
  DEFAULT_CLASSIFIER_STATUS,
  type ClassifierInput,
  type ClassifierStatus,
} from './features/command-classifier/classifier.ts';
import TelegramDialog from './features/telegram/TelegramDialog.vue';
import { telegramClient } from './features/telegram/telegram-client.ts';
import {
  DEFAULT_TELEGRAM_STATUS,
  paneIdForPty,
  turnInput,
  type AgentTurnEvent,
  type TelegramStatus,
} from './features/telegram/telegram.ts';
import UnfocusedWorkspaceOverlay from './features/workspace/UnfocusedWorkspaceOverlay.vue';
import {
  buildUnfocusedWorkspaceDisplay,
  createOverlayActivityTracker,
  SYSTEM_OVERLAY_EVENT,
} from './features/workspace/unfocused-overlay.ts';
import { createWorkspaceSession } from './features/workspace/workspace-session.ts';
import {
  createWorkspaceCatalog,
  findWorkspace,
  loadWorkspaceCatalog,
  sameWorkspaceSnapshot,
  setActiveWorkspace,
  windowTitleForWorkspace,
  type WorkspaceCatalog,
} from './features/workspace/workspace.ts';

const store = useLayoutStore();
const workspaceOperation = useWorkspaceOperationStore();
const errorStore = useErrorStore();
const appWindow = getCurrentWindow();
const home = ref<string>();
const localHost = ref<string>();
const ready = ref(false);
const windowFocused = ref(typeof document === 'undefined' ? true : document.hasFocus());
const pageHidden = ref(typeof document === 'undefined' ? false : document.hidden);
const systemOverlayActive = ref(false);
const pointerAwayIdle = ref(false);
const workspaceOverlayEnabled = ref(true);
const theme = ref<ThemeName>('cyan');
const fontFamily = ref<TerminalFontId>(DEFAULT_TERMINAL_FONT_ID);
const fontSize = ref<number>(DEFAULT_TERMINAL_FONT_SIZE);
const blockTelemetry = ref(false);
const closePromptVisible = ref(false);
const closeActiveItems = ref<string[]>([]);
const workspaceCatalog = ref<WorkspaceCatalog>(createWorkspaceCatalog());
const workspaceDialogVisible = ref(false);
const workspaceDialogMode = ref<'new' | 'save' | 'rename'>('new');
const renamingWorkspaceId = ref<string | null>(null);
const layoutRevision = ref(0);
const terminalSizes = ref<Record<string, { cols: number; rows: number }>>({});
const ptyIds = ref<Record<string, number>>({});
const remoteStatus = ref<RemoteStatus>(DEFAULT_REMOTE_STATUS);
const classifierStatus = ref<ClassifierStatus>(DEFAULT_CLASSIFIER_STATUS);
const telegramStatus = ref<TelegramStatus>(DEFAULT_TELEGRAM_STATUS);
const telegramDialogVisible = ref(false);
const telegramBusy = ref(false);
const telegramError = ref<string | undefined>();
const telegramTestResult = ref<string | undefined>();
const classifierDialogVisible = ref(false);
const classifierBusy = ref(false);
const classifierError = ref<string | undefined>();
const classifierTestResult = ref<string | undefined>();
const remoteDialogVisible = ref(false);
const remoteBusy = ref(false);
const remoteError = ref<string | undefined>();
const isMac = navigator.userAgent.includes('Mac');
const splitActions = splitToolbarActions(isMac);
const themeLabel = computed(() => (theme.value === 'cyan' ? 'Cian' : 'Menta'));
const paneCount = computed(() => Object.keys(store.panes).length);
const workspaceError = computed(() => errorStore.latestError?.message);
const activeWorkspace = computed(() =>
  findWorkspace(workspaceCatalog.value, workspaceCatalog.value.activeId),
);
const activeWorkspaceName = computed(() => activeWorkspace.value?.name);
const workspaceDirty = computed(() => {
  const current = activeWorkspace.value;
  if (!current) return false;
  return !sameWorkspaceSnapshot(current.snapshot, store.snapshot());
});
const windowTitle = computed(() => {
  const base = windowTitleForWorkspace(activeWorkspaceName.value);
  return store.attentionCount > 0 ? `● ${base}` : base;
});

const report = (error: unknown, fallback?: string) => {
  errorStore.report(error, fallback);
};

watch(
  windowTitle,
  (title) => {
    document.title = title;
    void appWindow.setTitle(title).catch(report);
  },
  { immediate: true },
);

const gitBranches = ref<Record<string, GitDirectoryInfo>>({});
const handoffPaths = ref<Record<string, string>>({});
const statusPane = computed<StatusPane | undefined>(() => {
  const pane = store.panes[store.activeId];
  if (!pane) return undefined;
  const size = terminalSizes.value[store.activeId];
  const paneCwd = pane.cwd ?? pane.startCwd;
  const gitInfo = paneCwd ? gitBranches.value[paneCwd] : undefined;
  return {
    title: paneTitle(pane),
    path: shortPath(pane.cwd, home.value, 160),
    ...(pane.cwd ? { fullPath: pane.cwd } : {}),
    ...(pane.command ? { command: pane.command } : {}),
    ...(pane.agent ? { agent: pane.agent } : {}),
    ...(gitInfo?.branch ? { branch: gitInfo.branch } : {}),
    ...(gitInfo?.status ? { gitStatus: gitInfo.status } : {}),
    ...(size ? { cols: size.cols, rows: size.rows } : {}),
  };
});

const runProcesses = ref<RunProcessInfo[]>([]);
const agentUsageByProvider = ref<Record<string, AgentUsageSnapshot>>({});
const kiroUsageByPane = ref<Record<string, AgentUsageSnapshot>>({});
const claudeHookStatus = ref<ClaudeHookStatus>({ installed: false, hasUsageFile: false });
const usageDialogPaneId = ref<string | null>(null);
const usageBusy = ref(false);
const usageError = ref<string | undefined>();
let kiroQueryTimers: number[] = [];

const activeAgents = computed(() => activeAgentProviders(store.panes));
const activeAgentsKey = computed(() => activeAgents.value.join('\0'));
const usageDialogProvider = computed<AgentProvider | null>(() => {
  const paneId = usageDialogPaneId.value;
  if (!paneId) return null;
  return store.panes[paneId]?.agent?.provider ?? null;
});
const usageDialogSnapshot = computed<AgentUsageSnapshot | undefined>(() => {
  const paneId = usageDialogPaneId.value;
  const provider = usageDialogProvider.value;
  if (!paneId || !provider) return undefined;
  return kiroUsageByPane.value[paneId] ?? agentUsageByProvider.value[provider];
});

function clearKiroQueryTimers() {
  for (const timer of kiroQueryTimers) window.clearTimeout(timer);
  kiroQueryTimers = [];
}

async function refreshAgentUsage(providers: AgentProvider[] = activeAgents.value, force = false) {
  if (providers.length === 0) return;
  try {
    const fetched = await agentUsageClient.fetch(providers, force);
    const merged = { ...agentUsageByProvider.value, ...fetched };
    if (!sameUsageSnapshots(agentUsageByProvider.value, merged)) {
      agentUsageByProvider.value = merged;
    }
    if (providers.includes('claude')) {
      claudeHookStatus.value = await agentUsageClient
        .claudeHookStatus()
        .catch(() => claudeHookStatus.value);
    }
  } catch {
    // Non-Tauri preview environments or unavailable CLI: ignore in background polling.
  }
}

function readKiroUsageFromPane(paneId: string): boolean {
  const text = terminals.get(paneId)?.readRecentText?.(100) ?? '';
  const parsed = parseKiroUsageOutput(text);
  if (!parsed) return false;
  kiroUsageByPane.value = { ...kiroUsageByPane.value, [paneId]: parsed };
  return true;
}

async function openUsageDialog(paneId: string) {
  const provider = store.panes[paneId]?.agent?.provider;
  if (!provider) return;
  usageDialogPaneId.value = paneId;
  usageError.value = undefined;
  if (provider === 'kiro') {
    readKiroUsageFromPane(paneId);
  }
  usageBusy.value = true;
  try {
    await refreshAgentUsage([provider], provider === 'claude');
  } finally {
    usageBusy.value = false;
  }
}

async function onRefreshUsageDialog() {
  const paneId = usageDialogPaneId.value;
  const provider = usageDialogProvider.value;
  if (!paneId || !provider) return;
  usageBusy.value = true;
  usageError.value = undefined;
  try {
    if (provider === 'kiro') {
      if (!readKiroUsageFromPane(paneId)) {
        usageError.value = 'No se detectó salida de /usage en la pantalla actual.';
      }
      return;
    }
    await refreshAgentUsage([provider], true);
  } catch (error) {
    usageError.value = error instanceof Error ? error.message : String(error);
  } finally {
    usageBusy.value = false;
  }
}

async function onInstallClaudeHook() {
  usageBusy.value = true;
  usageError.value = undefined;
  try {
    claudeHookStatus.value = await agentUsageClient.installClaudeHook();
    await refreshAgentUsage(['claude'], true);
  } catch (error) {
    usageError.value = error instanceof Error ? error.message : String(error);
  } finally {
    usageBusy.value = false;
  }
}

async function onUninstallClaudeHook() {
  usageBusy.value = true;
  usageError.value = undefined;
  try {
    claudeHookStatus.value = await agentUsageClient.uninstallClaudeHook();
    await refreshAgentUsage(['claude'], true);
  } catch (error) {
    usageError.value = error instanceof Error ? error.message : String(error);
  } finally {
    usageBusy.value = false;
  }
}

async function onQueryKiroUsage() {
  const paneId = usageDialogPaneId.value;
  if (!paneId) return;
  const handle = terminals.get(paneId);
  if (!handle?.sendInput) {
    usageError.value = 'La terminal de Kiro todavía no está lista.';
    return;
  }
  usageBusy.value = true;
  usageError.value = undefined;
  clearKiroQueryTimers();
  try {
    await handle.sendInput('/usage\r');
    kiroQueryTimers.push(
      window.setTimeout(() => {
        if (readKiroUsageFromPane(paneId)) {
          usageBusy.value = false;
          clearKiroQueryTimers();
        }
      }, 1500),
      window.setTimeout(() => {
        if (!readKiroUsageFromPane(paneId)) {
          usageError.value =
            'Se envió /usage a la terminal; si aún está cargando, pulsa «Leer pantalla» en unos segundos.';
        }
        usageBusy.value = false;
        clearKiroQueryTimers();
      }, 3800),
    );
  } catch (error) {
    usageError.value = error instanceof Error ? error.message : String(error);
    usageBusy.value = false;
  }
}

function onReadKiroScreen() {
  const paneId = usageDialogPaneId.value;
  if (!paneId) return;
  usageError.value = undefined;
  if (!readKiroUsageFromPane(paneId)) {
    usageError.value = 'No se encontró una respuesta de /usage visible en esta terminal.';
  }
}

const activeCwds = computed(() => splitDirectories(store.panes));
// A string only changes when the folders do, not on every pane update (e.g.
// a title spinner), so the watcher below does not re-query on those.
const activeCwdsKey = computed(() => activeCwds.value.join('\0'));

async function refreshRunProcesses() {
  const cwds = activeCwds.value;
  let next: RunProcessInfo[] = [];
  if (cwds.length > 0) {
    try {
      next = await runProcessesClient.detect(cwds);
    } catch {
      next = [];
    }
  }
  if (!sameRunProcesses(runProcesses.value, next)) runProcesses.value = next;
}

async function refreshGitBranches() {
  const cwds = activeCwds.value;
  let next: Record<string, GitDirectoryInfo> = {};
  if (cwds.length > 0) {
    try {
      const list = await gitClient.detect(cwds);
      next = gitBranchMap(list);
    } catch {
      next = {};
    }
  }
  if (!sameGitBranches(gitBranches.value, next)) gitBranches.value = next;
}

async function refreshHandoffs() {
  const cwds = activeCwds.value;
  let next: Record<string, string> = {};
  if (cwds.length > 0) {
    try {
      const list = await filesClient.detectHandoffs(cwds);
      next = handoffMap(list);
    } catch {
      next = {};
    }
  }
  if (!sameHandoffMap(handoffPaths.value, next)) handoffPaths.value = next;
}

const statusPoller = createVisibilityPoller({
  intervalMs: 3000,
  isHidden: () => document.hidden,
  tick: async () => {
    await Promise.all([refreshRunProcesses(), refreshGitBranches(), refreshHandoffs()]);
  },
});

const usagePoller = createVisibilityPoller({
  intervalMs: 60_000,
  isHidden: () => document.hidden,
  tick: async () => {
    if (activeAgents.value.length > 0) {
      await refreshAgentUsage(activeAgents.value, false);
    }
  },
});

function onVisibilityChange() {
  pageHidden.value = document.hidden;
  statusPoller.onVisibilityChange();
  usagePoller.onVisibilityChange();
}

watch(
  () => Object.keys(store.panes),
  (liveIds) => {
    const live = new Set(liveIds);
    for (const id of Object.keys(terminalSizes.value)) {
      if (!live.has(id)) delete terminalSizes.value[id];
    }
    for (const id of Object.keys(ptyIds.value)) {
      if (!live.has(id)) delete ptyIds.value[id];
    }
    for (const id of Object.keys(kiroUsageByPane.value)) {
      if (!live.has(id)) delete kiroUsageByPane.value[id];
    }
    if (usageDialogPaneId.value && !live.has(usageDialogPaneId.value)) {
      usageDialogPaneId.value = null;
    }
  },
);

const workspaceDialogInitialName = computed(() => {
  if (workspaceDialogMode.value === 'rename' && renamingWorkspaceId.value) {
    return findWorkspace(workspaceCatalog.value, renamingWorkspaceId.value)?.name ?? '';
  }
  if (workspaceDialogMode.value === 'save') {
    return activeWorkspaceName.value ?? '';
  }
  return '';
});
const workspaceDialogTitle = computed(() => {
  if (workspaceDialogMode.value === 'new') return 'Nuevo workspace';
  if (workspaceDialogMode.value === 'save') return 'Guardar workspace';
  return 'Renombrar workspace';
});
const workspaceDialogDescription = computed(() => {
  if (workspaceDialogMode.value === 'new') {
    return 'Crea un espacio para guardar esta distribución y sus agentes.';
  }
  if (workspaceDialogMode.value === 'save') {
    return 'Asigna un nombre al workspace actual para poder restaurarlo después.';
  }
  return 'Asigna un nuevo nombre a este workspace.';
});
const densityStyle = {
  '--toolbar-height': `${UI_DENSITY.toolbarHeight}px`,
  '--toolbar-font-size': `${UI_DENSITY.toolbarFontSize}px`,
};

const unfocusedOverlayDisplay = computed(() => {
  const activePane = store.panes[store.activeId];
  return buildUnfocusedWorkspaceDisplay({
    enabled: workspaceOverlayEnabled.value,
    focused: windowFocused.value,
    pageHidden: pageHidden.value,
    systemOverlayActive: systemOverlayActive.value,
    pointerAwayIdle: pointerAwayIdle.value,
    workspaceName: activeWorkspaceName.value,
    workspaceDirty: workspaceDirty.value,
    paneCount: paneCount.value,
    activePaneName: activePane?.name,
    activePaneCwd: activePane?.cwd ?? activePane?.startCwd,
    home: home.value,
    attentionCount: store.attentionCount,
  });
});

let allowWindowClose = false;
let unlistenClose: (() => void) | undefined;
let unlistenWindowFocus: UnlistenFn | undefined;
let unlistenSystemOverlay: UnlistenFn | undefined;
let unlistenWorkspaceOverlay: UnlistenFn | undefined;
let unlistenRequestClose: UnlistenFn | undefined;
let unlistenWorkspaces: UnlistenFn | undefined;
let unlistenTelemetry: UnlistenFn | undefined;
let unlistenRemoteStatus: UnlistenFn | undefined;
let unlistenCommandAlert: UnlistenFn | undefined;
let unlistenAgentTurn: UnlistenFn | undefined;
let unlistenClassifierStatus: UnlistenFn | undefined;
let lastPublishedRemoteSummary: RemoteWindowSummary | null = null;
let remotePublishTimer: number | undefined;

const remoteSummary = computed(() =>
  buildRemoteWindowSummary({
    windowId: appWindow.label,
    workspaceId: workspaceCatalog.value.activeId,
    workspaceName: activeWorkspaceName.value ?? null,
    activePaneId: store.activeId,
    panes: store.panes,
    ptyIds: ptyIds.value,
    terminalSizes: terminalSizes.value,
    gitBranches: gitBranches.value,
    agentUsage: agentUsageByProvider.value,
    paneAgentUsage: kiroUsageByPane.value,
  }),
);
const remoteSummaryKey = computed(() => JSON.stringify(remoteSummary.value));

function scheduleRemotePublish() {
  if (remotePublishTimer !== undefined) {
    window.clearTimeout(remotePublishTimer);
  }
  remotePublishTimer = window.setTimeout(() => {
    remotePublishTimer = undefined;
    const summary = remoteSummary.value;
    if (sameRemoteWindowSummary(lastPublishedRemoteSummary, summary)) return;
    lastPublishedRemoteSummary = summary;
    void remoteClient.publishWindow(summary).catch(() => {
      // Remote manager may be unavailable in non-Tauri preview environments.
    });
  }, 200);
}

function onPanePtyReady(paneId: string, ptyId: number) {
  ptyIds.value = { ...ptyIds.value, [paneId]: ptyId };
}

function onPaneAttention(paneId: string, kind: 'bell' | 'notification', message?: string) {
  if (remoteStatus.value.state !== 'connected') return;
  const pane = store.panes[paneId];
  if (!pane) return;
  void remoteClient
    .notifyAttention({
      workspaceName: activeWorkspaceName.value ?? null,
      paneId,
      paneTitle: paneTitle(pane),
      kind,
      ...(message ? { message } : {}),
    })
    .catch(() => {});
}

async function onRemoteConnect(payload: {
  serverUrl: string;
  deviceToken: string;
  keepAwake: boolean;
}) {
  remoteBusy.value = true;
  remoteError.value = undefined;
  try {
    remoteStatus.value = await remoteClient.configure({
      serverUrl: payload.serverUrl,
      deviceToken: payload.deviceToken.trim() || null,
      enabled: true,
      keepAwake: payload.keepAwake,
    });
    lastPublishedRemoteSummary = null;
    scheduleRemotePublish();
  } catch (error) {
    remoteError.value = error instanceof Error ? error.message : String(error);
  } finally {
    remoteBusy.value = false;
  }
}

async function onRemoteDisconnect() {
  remoteBusy.value = true;
  remoteError.value = undefined;
  try {
    remoteStatus.value = await remoteClient.disconnect();
  } catch (error) {
    remoteError.value = error instanceof Error ? error.message : String(error);
  } finally {
    remoteBusy.value = false;
  }
}

async function runRemote(task: () => Promise<RemoteStatus>) {
  remoteBusy.value = true;
  remoteError.value = undefined;
  try {
    remoteStatus.value = await task();
  } catch (error) {
    remoteError.value = error instanceof Error ? error.message : String(error);
  } finally {
    remoteBusy.value = false;
  }
}

function onRemoteToggleKeepAwake(keepAwake: boolean) {
  return runRemote(() => remoteClient.setKeepAwake(keepAwake));
}

function onRemoteAuthorize(fingerprint: string, allow: boolean) {
  return runRemote(() => remoteClient.authorizeClient(fingerprint, allow));
}

function onRemoteRevoke(fingerprint: string) {
  return runRemote(() => remoteClient.revokeClient(fingerprint));
}

// A phone asking for access opens the dialog, so the request is not missed.
let previousPending = 0;
function onRemoteStatus(next: RemoteStatus) {
  if (next.pendingClients.length > previousPending) remoteDialogVisible.value = true;
  previousPending = next.pendingClients.length;
  remoteStatus.value = next;
}

const actions = createPaneActions({
  store,
  terminal: terminals.get,
  clipboard: { readText, writeText },
  confirmPaste: (lines) =>
    ask(`Vas a pegar ${lines} líneas; cada una puede ejecutarse como comando.`, {
      title: 'Pegar varias líneas',
      kind: 'warning',
      okLabel: 'Pegar',
      cancelLabel: 'Cancelar',
    }),
  confirmClose: (target) => {
    const { title, message } = formatClosePaneConfirmation(target);
    return ask(message, {
      title,
      kind: 'warning',
      okLabel: 'Cerrar split',
      cancelLabel: 'Cancelar',
    });
  },
  closeWindow: () => appWindow.close(),
  showActivity: (paneId) => openActivity(paneId),
});

// Commands dashboard: what the backend logged for this window's splits.
const activityOpen = ref(false);
const activityPaneId = ref<string | null>(null);
const activityScope = ref<'pane' | 'window'>('window');
const activityItems = ref<ActivityItem[]>([]);
const activityOnlyRisky = ref(true);
const activityLoading = ref(false);
const activityError = ref<string | undefined>();
const allowlist = ref<AllowEntry[]>([]);
const activityScopedItems = computed(() =>
  itemsForPane(
    activityItems.value,
    activityScope.value === 'window' || activityPaneId.value === null
      ? null
      : ptyIds.value[activityPaneId.value],
    false,
  ),
);
const activityPaneTitles = computed(() => {
  const titles: Record<number, string> = {};
  for (const [paneId, ptyId] of Object.entries(ptyIds.value)) {
    const pane = store.panes[paneId];
    if (pane) titles[ptyId] = paneTitle(pane);
  }
  return titles;
});
const activityTitle = computed(() => {
  if (activityScope.value === 'window') return activeWorkspaceName.value ?? 'Esta ventana';
  const pane = activityPaneId.value ? store.panes[activityPaneId.value] : undefined;
  return pane ? paneTitle(pane) : 'Split';
});
const paneAlerts = computed(() => Object.values(store.panes).map((pane) => pane.alert));

async function loadActivity() {
  activityLoading.value = true;
  activityError.value = undefined;
  try {
    [activityItems.value, allowlist.value] = await Promise.all([
      activityClient.list(),
      activityClient.allowlist(),
    ]);
  } catch (error) {
    activityError.value = error instanceof Error ? error.message : String(error);
  } finally {
    activityLoading.value = false;
  }
}

async function allowCommand(input: AllowInput) {
  try {
    await activityClient.allow(input);
  } catch (error) {
    activityError.value = error instanceof Error ? error.message : String(error);
    return;
  }
  await loadActivity();
}

async function unallowCommand(id: number) {
  try {
    await activityClient.unallow(id);
  } catch (error) {
    activityError.value = error instanceof Error ? error.message : String(error);
    return;
  }
  await loadActivity();
}

function openActivity(paneId: string) {
  activityPaneId.value = paneId;
  activityOpen.value = true;
  setActivityScope('pane');
}

function openCommandsDashboard() {
  activityPaneId.value = null;
  activityOpen.value = true;
  setActivityScope('window');
}

/// Viewing a scope marks its alerts as reviewed.
function setActivityScope(scope: 'pane' | 'window') {
  activityScope.value = activityPaneId.value === null ? 'window' : scope;
  for (const paneId of Object.keys(store.panes)) {
    if (activityScope.value === 'window' || paneId === activityPaneId.value) {
      store.clearAlert(paneId);
    }
  }
  void loadActivity();
}

function activityShowsPane(paneId: string): boolean {
  return (
    activityOpen.value && (activityScope.value === 'window' || activityPaneId.value === paneId)
  );
}

function onCommandAlert(item: ActivityItem) {
  const paneId = Object.keys(ptyIds.value).find((id) => ptyIds.value[id] === item.pty);
  if (!paneId) return;
  if (activityShowsPane(paneId)) void loadActivity();
  else store.markAlert(paneId, item);
  const pane = store.panes[paneId];
  if (remoteStatus.value.state !== 'connected' || !pane) return;
  void remoteClient
    .notifyAttention({
      workspaceName: activeWorkspaceName.value ?? null,
      paneId,
      paneTitle: paneTitle(pane),
      kind: 'notification',
      message: alertPushMessage(item),
    })
    .catch(() => {});
}

function onTerminalExit(paneId: string) {
  if (!store.close(paneId)) {
    void appWindow.close();
  }
}

const session = createWorkspaceSession({
  store: configClient,
  locks: workspaceLockClient,
  onError: (message, error) => {
    errorStore.report(error ?? message, message);
  },
});

async function loadDiskCatalog(): Promise<WorkspaceCatalog | null> {
  try {
    const raw = await configClient.read();
    return parseConfigFile(raw)?.catalog ?? null;
  } catch {
    return null;
  }
}

const workspaces = createWorkspaceController({
  store,
  operation: workspaceOperation,
  getCatalog: () => workspaceCatalog.value,
  setCatalog: (next) => {
    workspaceCatalog.value = next;
  },
  getHome: () => home.value,
  onLayoutChanged: () => {
    layoutRevision.value += 1;
  },
  readDiskCatalog: loadDiskCatalog,
  session,
  confirmDelete: (name) =>
    ask(`Se eliminará el workspace “${name}”.`, {
      title: 'Eliminar workspace',
      kind: 'warning',
      okLabel: 'Eliminar',
      cancelLabel: 'Cancelar',
    }),
  onError: (message) => errorStore.report(message),
  clearError: () => errorStore.clear(),
});

const overlayActivity = createOverlayActivityTracker({
  onChange: (idle) => {
    pointerAwayIdle.value = idle;
  },
});

function setWindowFocused(focused: boolean) {
  const wasFocused = windowFocused.value;
  windowFocused.value = focused;
  overlayActivity.setFocused(focused);
  if (focused && !wasFocused) {
    void workspaces.reloadWorkspaces();
    void statusPoller.trigger();
  }
}

function onWindowFocus() {
  setWindowFocused(true);
}

function onWindowBlur() {
  setWindowFocused(false);
}

function onPointerEnterOrMove() {
  overlayActivity.onPointerInside();
}

function onPointerLeave() {
  overlayActivity.onPointerLeave();
}

async function refreshCloseActiveItems() {
  const foregroundIds = new Set<string>();
  const checks = Object.entries(store.panes).map(async ([id, pane]) => {
    if (pane.command?.trim()) return;
    const busy = await terminals
      .get(id)
      ?.hasForegroundProcess?.()
      .catch(() => false);
    if (busy) foregroundIds.add(id);
  });
  await Promise.all(checks);
  closeActiveItems.value = listActivePaneWork(store.panes, foregroundIds);
}

function openClosePrompt() {
  closeActiveItems.value = listActivePaneWork(store.panes);
  closePromptVisible.value = true;
  void refreshCloseActiveItems();
}

function onKeydown(event: KeyboardEvent) {
  overlayActivity.onKeyActivity(event.key);
  if (event.key === 'Escape' && closePromptVisible.value) {
    event.preventDefault();
    event.stopPropagation();
    closePromptVisible.value = false;
    return;
  }

  if (isQuitShortcut(event, isMac) || isCloseWindowShortcut(event, isMac)) {
    event.preventDefault();
    event.stopPropagation();
    openClosePrompt();
    return;
  }

  if (hasOpenModalDialog(document)) {
    return;
  }

  const zoom = fontZoomAction(event, isMac);
  if (zoom) {
    event.preventDefault();
    event.stopPropagation();
    if (zoom === 'increase') increaseFontSize();
    else if (zoom === 'decrease') decreaseFontSize();
    else resetFontSize();
    return;
  }

  const nav = navigationShortcutAction(event, isMac);
  if (nav) {
    event.preventDefault();
    event.stopPropagation();
    if (nav === 'toggle-zoom') store.toggleZoom();
    else if (nav === 'focus-next') store.focusCycle(1);
    else if (nav === 'focus-prev') store.focusCycle(-1);
    else if (nav === 'focus-up') store.focusDirection('up');
    else if (nav === 'focus-down') store.focusDirection('down');
    else if (nav === 'focus-left') store.focusDirection('left');
    else if (nav === 'focus-right') store.focusDirection('right');
    return;
  }

  const action = shortcutAction(event, isMac);
  if (!action) return;
  if (event.target instanceof HTMLInputElement && (action === 'copy' || action === 'paste')) {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  actions.run(action, store.activeId).catch(report);
}

function openMenu(paneId: string, position: ContextMenuPosition) {
  const hasSelection = Boolean(terminals.get(paneId)?.getSelection());
  showPaneMenu(
    paneMenuItems({ hasSelection }),
    (action) => {
      actions.run(action, paneId).catch(report);
    },
    position,
  ).catch(report);
}

function persistSettings(): Promise<boolean> {
  return session.saveSettings({
    theme: theme.value,
    fontFamily: fontFamily.value,
    fontSize: fontSize.value,
  });
}

async function setTheme(next: ThemeName) {
  theme.value = next;
  document.documentElement.dataset.theme = next;
  await persistSettings();
  window.dispatchEvent(new CustomEvent<ThemeName>(THEME_CHANGE_EVENT, { detail: next }));
}

function toggleTheme() {
  void setTheme(nextTheme(theme.value));
}

async function setFontFamily(next: TerminalFontId) {
  fontFamily.value = next;
  await persistSettings();
}

async function setFontSize(next: number) {
  const clamped = clampFontSize(next);
  if (clamped === fontSize.value) return;
  fontSize.value = clamped;
  await persistSettings();
}

// Every window updates through TELEMETRY_CHANGED_EVENT.
function toggleTelemetry() {
  configClient.setTelemetryBlocked(!blockTelemetry.value).catch(report);
}

function applyWorkspaceOverlayEnabled(enabled: boolean) {
  workspaceOverlayEnabled.value = enabled;
  overlayActivity.setEnabled(enabled);
  if (!enabled) {
    systemOverlayActive.value = false;
  }
}

// Every window updates through WORKSPACE_OVERLAY_CHANGED_EVENT.
function toggleWorkspaceOverlay() {
  configClient.setWorkspaceOverlay(!workspaceOverlayEnabled.value).catch(report);
}

function increaseFontSize() {
  void setFontSize(fontSize.value + 1);
}

function decreaseFontSize() {
  void setFontSize(fontSize.value - 1);
}

function resetFontSize() {
  void setFontSize(DEFAULT_TERMINAL_FONT_SIZE);
}

function runToolbarAction(action: SplitToolbarAction['id']) {
  actions.run(action, store.activeId).catch(report);
}

function onPaneSize(paneId: string, cols: number, rows: number) {
  terminalSizes.value[paneId] = { cols, rows };
}

function openWorkspaceDialog(mode: 'new' | 'save') {
  renamingWorkspaceId.value = null;
  errorStore.clear();
  workspaceDialogMode.value = mode;
  workspaceDialogVisible.value = true;
}

function startRenameWorkspace(id: string) {
  if (!findWorkspace(workspaceCatalog.value, id)) return;
  renamingWorkspaceId.value = id;
  errorStore.clear();
  workspaceDialogMode.value = 'rename';
  workspaceDialogVisible.value = true;
}

async function saveWorkspaceFromMenu() {
  if (
    workspaceCatalog.value.activeId &&
    findWorkspace(workspaceCatalog.value, workspaceCatalog.value.activeId)
  ) {
    await workspaces.saveCurrentWorkspace();
  } else {
    openWorkspaceDialog('save');
  }
}

async function submitWorkspaceName(name: string) {
  let saved = false;
  if (workspaceDialogMode.value === 'new') {
    saved = await workspaces.createNewWorkspace(name);
  } else if (workspaceDialogMode.value === 'save') {
    saved = await workspaces.saveCurrentWorkspace(name);
  } else if (workspaceDialogMode.value === 'rename' && renamingWorkspaceId.value) {
    saved = await workspaces.renameWorkspace(renamingWorkspaceId.value, name);
  }
  if (saved) {
    workspaceDialogVisible.value = false;
    renamingWorkspaceId.value = null;
  }
}

async function finishClose(saveWorkspace: boolean) {
  if (!(await workspaces.prepareWindowClose(saveWorkspace))) return;
  closePromptVisible.value = false;
  allowWindowClose = true;
  try {
    await appWindow.close();
  } catch (error) {
    allowWindowClose = false;
    report(error);
  }
}

onMounted(async () => {
  // Capture phase: runs before xterm handles the key.
  window.addEventListener('keydown', onKeydown, true);
  try {
    unlistenClose = await appWindow.onCloseRequested((event) => {
      sendHeartbeat();
      if (allowWindowClose) return;
      event.preventDefault();
      openClosePrompt();
    });
    unlistenWindowFocus = await appWindow.onFocusChanged(({ payload: focused }) => {
      setWindowFocused(focused);
    });
    setWindowFocused(await appWindow.isFocused().catch(() => windowFocused.value));
    unlistenSystemOverlay = await tauriListen<boolean>(SYSTEM_OVERLAY_EVENT, (event) => {
      systemOverlayActive.value = event.payload === true;
    });
    unlistenRequestClose = await tauriListen('zu-term://request-close', () => {
      sendHeartbeat();
      closePromptVisible.value = true;
      closeActiveItems.value = listActivePaneWork(store.panes);
      void refreshCloseActiveItems();
    });
  } catch (error) {
    report(error);
  }
  try {
    const [homePath, hostname, launchCwd] = await Promise.all([
      homeDir(),
      localHostname(),
      initialCwd(),
    ]);
    let rawConfig: string | null = null;
    let configRead = true;
    try {
      rawConfig = await configClient.read();
    } catch (error) {
      configRead = false;
      report(error);
    }
    const config = parseConfigFile(rawConfig);
    theme.value = config?.theme ?? loadTheme(window.localStorage);
    fontFamily.value = config?.fontFamily ?? DEFAULT_TERMINAL_FONT_ID;
    fontSize.value = config?.fontSize ?? DEFAULT_TERMINAL_FONT_SIZE;
    blockTelemetry.value = config?.blockTelemetry ?? false;
    applyWorkspaceOverlayEnabled(config?.workspaceOverlay ?? true);
    document.documentElement.dataset.theme = theme.value;
    home.value = homePath;
    localHost.value = hostname;
    const catalog =
      config?.catalog ?? loadWorkspaceCatalog(window.localStorage) ?? createWorkspaceCatalog();
    const startupCatalog = setActiveWorkspace(catalog, null);
    workspaceCatalog.value = startupCatalog;
    store.init(launchCwd ?? homePath);
    if (configRead && !config) {
      // First run (or an unreadable file): store the migrated localStorage
      // data; the backend never replaces a valid config.
      const initial = createConfigFile(
        theme.value,
        startupCatalog,
        fontFamily.value,
        fontSize.value,
      );
      configClient.importConfig(JSON.stringify(initial)).catch(report);
    }
    ready.value = true;
    try {
      unlistenWorkspaces = await tauriListen(WORKSPACES_UPDATED_EVENT, () => {
        void workspaces.reloadWorkspaces();
      });
      unlistenTelemetry = await tauriListen<boolean>(TELEMETRY_CHANGED_EVENT, (event) => {
        blockTelemetry.value = event.payload === true;
      });
      unlistenWorkspaceOverlay = await tauriListen<boolean>(
        WORKSPACE_OVERLAY_CHANGED_EVENT,
        (event) => {
          applyWorkspaceOverlayEnabled(event.payload !== false);
        },
      );
      unlistenRemoteStatus = await tauriListen<RemoteStatus>(REMOTE_STATUS_EVENT, (event) => {
        onRemoteStatus(event.payload);
      });
      unlistenCommandAlert = await activityClient.onAlert(onCommandAlert);
      unlistenAgentTurn = await telegramClient.onTurn(onAgentTurn);
      unlistenClassifierStatus = await classifierClient.onStatus((next) => {
        classifierStatus.value = next;
      });
      classifierStatus.value = await classifierClient
        .status()
        .catch(() => DEFAULT_CLASSIFIER_STATUS);
      telegramStatus.value = await telegramClient.status().catch(() => DEFAULT_TELEGRAM_STATUS);
      remoteStatus.value = await remoteClient.status().catch(() => DEFAULT_REMOTE_STATUS);
      scheduleRemotePublish();
    } catch (error) {
      report(error);
    }
    window.addEventListener('focus', onWindowFocus);
    window.addEventListener('blur', onWindowBlur);
    document.addEventListener('mouseenter', onPointerEnterOrMove);
    document.addEventListener('mouseleave', onPointerLeave);
    window.addEventListener('pointermove', onPointerEnterOrMove, { passive: true });
    window.addEventListener('pointerdown', onPointerEnterOrMove, { passive: true });
    window.addEventListener('wheel', onPointerEnterOrMove, { passive: true });
    window.addEventListener('error', onWindowError);
    window.addEventListener('unhandledrejection', onUnhandledRejection);
    document.addEventListener('visibilitychange', onVisibilityChange);
    // Workspace changes arrive through WORKSPACES_UPDATED_EVENT from the backend.
    statusPoller.start();
    usagePoller.start();
  } catch (error) {
    report(error);
  }
});

function openClassifier() {
  classifierError.value = undefined;
  classifierTestResult.value = undefined;
  classifierDialogVisible.value = true;
}

async function runClassifierAction(action: () => Promise<ClassifierStatus | string>) {
  classifierBusy.value = true;
  classifierError.value = undefined;
  classifierTestResult.value = undefined;
  try {
    const result = await action();
    if (typeof result === 'string') classifierTestResult.value = result;
    else classifierStatus.value = result;
  } catch (error) {
    classifierError.value = error instanceof Error ? error.message : String(error);
  } finally {
    classifierBusy.value = false;
  }
}

function onClassifierSave(input: ClassifierInput) {
  void runClassifierAction(() => classifierClient.configure(input));
}

function onClassifierSetEnabled(enabled: boolean) {
  void runClassifierAction(() => classifierClient.setEnabled(enabled));
}

function onClassifierTest() {
  void runClassifierAction(() => classifierClient.test());
}

function openTelegram() {
  telegramError.value = undefined;
  telegramTestResult.value = undefined;
  telegramDialogVisible.value = true;
  void telegramClient
    .status()
    .then((next) => (telegramStatus.value = next))
    .catch(() => {});
}

async function runTelegramAction(action: () => Promise<TelegramStatus | string>) {
  telegramBusy.value = true;
  telegramError.value = undefined;
  telegramTestResult.value = undefined;
  try {
    const result = await action();
    if (typeof result === 'string') telegramTestResult.value = result;
    else telegramStatus.value = result;
  } catch (error) {
    telegramError.value = error instanceof Error ? error.message : String(error);
  } finally {
    telegramBusy.value = false;
  }
}

function onTelegramToken(token: string) {
  void runTelegramAction(() => telegramClient.configure(token));
}

function onTelegramLink() {
  void runTelegramAction(() => telegramClient.link());
}

function onTelegramSetEnabled(enabled: boolean) {
  void runTelegramAction(() => telegramClient.setEnabled(enabled));
}

function onTelegramTest() {
  void runTelegramAction(() => telegramClient.test());
}

function onTelegramForget() {
  void runTelegramAction(() => telegramClient.forget());
}

function onTelegramClaudeHook(install: boolean) {
  void runTelegramAction(() =>
    install ? telegramClient.installClaudeHook() : telegramClient.uninstallClaudeHook(),
  );
}

function onTelegramAntigravityHook(install: boolean) {
  void runTelegramAction(() =>
    install ? telegramClient.installAntigravityHook() : telegramClient.uninstallAntigravityHook(),
  );
}

function onAgentTurn(event: AgentTurnEvent) {
  const paneId = paneIdForPty(ptyIds.value, event.ptyId);
  if (paneId) onPaneTurn(paneId, event.agent);
}

// An agent's end-of-turn hook wrote to this pane's terminal or turn spool:
// tell Telegram (the backend drops it when notices are off or too frequent).
function onPaneTurn(paneId: string, provider: AgentProvider) {
  const pane = store.panes[paneId];
  if (!pane) return;
  const input = turnInput(paneId, pane, activeWorkspaceName.value, provider);
  if (input) void telegramClient.notifyTurn(input).catch(() => {});
}

function openDiagnosticLog() {
  diagnosticsClient.openLog().catch(report);
}

function onWindowError(event: ErrorEvent) {
  errorStore.report(event.error ?? event.message);
}

function onUnhandledRejection(event: PromiseRejectionEvent) {
  errorStore.report(event.reason);
}

watch(activeCwdsKey, () => {
  void statusPoller.trigger();
});

watch(activeAgentsKey, () => {
  if (activeAgents.value.length > 0) {
    void refreshAgentUsage(activeAgents.value, false);
  }
});

watch(remoteSummaryKey, () => {
  scheduleRemotePublish();
});

onBeforeUnmount(() => {
  clearKiroQueryTimers();
  if (remotePublishTimer !== undefined) {
    window.clearTimeout(remotePublishTimer);
  }
  statusPoller.stop();
  usagePoller.stop();
  overlayActivity.dispose();
  document.removeEventListener('visibilitychange', onVisibilityChange);
  document.removeEventListener('mouseenter', onPointerEnterOrMove);
  document.removeEventListener('mouseleave', onPointerLeave);
  window.removeEventListener('keydown', onKeydown, true);
  window.removeEventListener('focus', onWindowFocus);
  window.removeEventListener('blur', onWindowBlur);
  window.removeEventListener('pointermove', onPointerEnterOrMove);
  window.removeEventListener('pointerdown', onPointerEnterOrMove);
  window.removeEventListener('wheel', onPointerEnterOrMove);
  window.removeEventListener('error', onWindowError);
  window.removeEventListener('unhandledrejection', onUnhandledRejection);
  unlistenClose?.();
  unlistenWindowFocus?.();
  unlistenSystemOverlay?.();
  unlistenWorkspaceOverlay?.();
  unlistenRequestClose?.();
  unlistenWorkspaces?.();
  unlistenTelemetry?.();
  unlistenRemoteStatus?.();
  unlistenCommandAlert?.();
  unlistenAgentTurn?.();
  unlistenClassifierStatus?.();
});
</script>

<template>
  <main class="app-shell" :style="densityStyle">
    <AppToolbar
      :active-workspace-id="workspaceCatalog.activeId"
      :workspaces="workspaceCatalog.workspaces"
      :workspace-error="workspaceError"
      :workspace-busy="workspaceOperation.busy"
      :workspace-dirty="workspaceDirty"
      :workspace-overlay-enabled="workspaceOverlayEnabled"
      :font-family="fontFamily"
      :font-size="fontSize"
      :split-actions="splitActions"
      :theme-label="themeLabel"
      :is-mac="isMac"
      :remote-status="remoteStatus"
      @save-workspace="saveWorkspaceFromMenu"
      @rename-workspace="startRenameWorkspace"
      @new-workspace="openWorkspaceDialog('new')"
      @select-workspace="(id) => void workspaces.restoreWorkspace(id)"
      @delete-workspace="(id) => void workspaces.deleteWorkspace(id)"
      @open-workspace-menu="() => void workspaces.reloadWorkspaces()"
      @toggle-workspace-overlay="toggleWorkspaceOverlay"
      @update-font-family="setFontFamily"
      @decrease-font-size="decreaseFontSize"
      @increase-font-size="increaseFontSize"
      @run-split-action="runToolbarAction"
      @toggle-theme="toggleTheme"
      @open-remote="
        remoteError = undefined;
        remoteDialogVisible = true;
      "
    />
    <ErrorArea
      :errors="errorStore.errors"
      :visible="errorStore.visible"
      @dismiss="errorStore.dismiss"
      @clear="errorStore.clear"
      @toggle="errorStore.toggleVisible"
    />
    <LayoutView
      v-if="ready"
      :key="layoutRevision"
      class="layout-view"
      :home="home"
      :local-host="localHost"
      :theme="theme"
      :font-family="fontFamily"
      :font-size="fontSize"
      :git-branches="gitBranches"
      :handoffs="handoffPaths"
      :agent-usage="agentUsageByProvider"
      :pane-agent-usage="kiroUsageByPane"
      @menu="openMenu"
      @size="onPaneSize"
      @pty-ready="onPanePtyReady"
      @attention="onPaneAttention"
      @turn="onPaneTurn"
      @show-usage="openUsageDialog"
      @show-activity="openActivity"
      @close="(paneId) => actions.run('close', paneId).catch(report)"
      @exit="(paneId) => onTerminalExit(paneId)"
      @paste="(paneId, text) => actions.pasteText(paneId, text).catch(report)"
    />
    <StatusBar
      :workspace-name="activeWorkspaceName"
      :pane="statusPane"
      :pane-count="paneCount"
      :run-processes="runProcesses"
      :home="home"
      :error-count="errorStore.errorCount"
      :telemetry-blocked="blockTelemetry"
      :classifier="classifierStatus"
      :telegram="telegramStatus"
      :pane-alerts="paneAlerts"
      @toggle-errors="errorStore.toggleVisible"
      @toggle-telemetry="toggleTelemetry"
      @open-log="openDiagnosticLog"
      @open-classifier="openClassifier"
      @open-telegram="openTelegram"
      @open-commands="openCommandsDashboard"
    />
    <CloseConfirmDialog
      :visible="closePromptVisible"
      :error="workspaceError"
      :active-items="closeActiveItems"
      @cancel="closePromptVisible = false"
      @confirm="finishClose"
    />
    <WorkspaceNameDialog
      :visible="workspaceDialogVisible"
      :title="workspaceDialogTitle"
      :description="workspaceDialogDescription"
      :initial-name="workspaceDialogInitialName"
      :error="workspaceError"
      @cancel="
        workspaceDialogVisible = false;
        renamingWorkspaceId = null;
      "
      @submit="submitWorkspaceName"
    />
    <RemoteDialog
      :visible="remoteDialogVisible"
      :status="remoteStatus"
      :busy="remoteBusy"
      :error="remoteError"
      @close="remoteDialogVisible = false"
      @connect="onRemoteConnect"
      @disconnect="onRemoteDisconnect"
      @toggle-keep-awake="onRemoteToggleKeepAwake"
      @authorize="onRemoteAuthorize"
      @revoke="onRemoteRevoke"
    />
    <ActivityDialog
      :visible="activityOpen"
      :title="activityTitle"
      :scope="activityScope"
      :can-scope-pane="activityPaneId !== null"
      :items="activityScopedItems"
      :pane-titles="activityPaneTitles"
      :only-risky="activityOnlyRisky"
      :loading="activityLoading"
      :error="activityError"
      :allowlist="allowlist"
      @close="activityOpen = false"
      @scope="setActivityScope"
      @refresh="loadActivity"
      @toggle-risky="activityOnlyRisky = !activityOnlyRisky"
      @configure="openClassifier"
      @allow="allowCommand"
      @unallow="unallowCommand"
    />
    <ClassifierDialog
      :visible="classifierDialogVisible"
      :status="classifierStatus"
      :busy="classifierBusy"
      :error="classifierError"
      :test-result="classifierTestResult"
      @close="classifierDialogVisible = false"
      @save="onClassifierSave"
      @set-enabled="onClassifierSetEnabled"
      @test="onClassifierTest"
    />
    <TelegramDialog
      :visible="telegramDialogVisible"
      :status="telegramStatus"
      :busy="telegramBusy"
      :error="telegramError"
      :test-result="telegramTestResult"
      @close="telegramDialogVisible = false"
      @save-token="onTelegramToken"
      @link="onTelegramLink"
      @set-enabled="onTelegramSetEnabled"
      @set-claude-hook="onTelegramClaudeHook"
      @set-antigravity-hook="onTelegramAntigravityHook"
      @test="onTelegramTest"
      @forget="onTelegramForget"
    />
    <AgentUsageDialog
      :visible="usageDialogPaneId !== null && usageDialogProvider !== null"
      :provider="usageDialogProvider"
      :snapshot="usageDialogSnapshot"
      :busy="usageBusy"
      :error="usageError"
      :claude-hook="claudeHookStatus"
      @close="
        usageDialogPaneId = null;
        clearKiroQueryTimers();
      "
      @refresh="onRefreshUsageDialog"
      @install-claude-hook="onInstallClaudeHook"
      @uninstall-claude-hook="onUninstallClaudeHook"
      @query-kiro="onQueryKiroUsage"
      @read-kiro-screen="onReadKiroScreen"
    />
    <UnfocusedWorkspaceOverlay :display="unfocusedOverlayDisplay" />
  </main>
</template>

<style scoped>
.app-shell {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: radial-gradient(circle at 0 0, var(--accent-soft), transparent 28%), var(--bg);
}

.layout-view {
  flex: 1;
  min-height: 0;
}
</style>
