<script setup lang="ts">
// Panes render as a flat keyed list positioned from the split tree, so a split
// never remounts (and kills) an existing terminal.
import { computed, ref, useTemplateRef } from 'vue';
import { useErrorStore, useLayoutStore } from '../../core/app-stores.ts';
import PaneHeader from '../pane-header/PaneHeader.vue';
import { paneTitle, shortPath } from '../pane-header/pane-title.ts';
import TerminalPane from '../terminal/TerminalPane.vue';
import GitDiffDialog from '../git/GitDiffDialog.vue';
import { gitClient } from '../git/git-client.ts';
import { createGitView } from '../git/git-view.ts';
import FileBrowserDialog from '../files/FileBrowserDialog.vue';
import { filesClient } from '../files/files-client.ts';
import { createFilesView } from '../files/files-view.ts';
import type { TerminalLinkEditorTarget } from '../links/link-client.ts';
import type { AgentUsageSnapshot } from '../agent-usage/agent-usage.ts';
import { agentSessionTone, type AgentProvider } from '../workspace/agent.ts';
import { contextMenuPosition, type ContextMenuPosition } from '../context-menu/position.ts';
import type { ThemeName } from '../theme/theme.ts';
import { computeGeometry, ratioAt, type Divider, type Rect } from './layout-geometry.ts';
import {
  bindDividerDrag,
  dropZoneAt,
  layoutEdgeAt,
  type DropZone,
  type EdgeZone,
} from './layout-dnd.ts';
import { movePane, movePaneToEdge, type LayoutNode } from './layout-tree.ts';
import type { GitDirectoryInfo } from '../git/git.ts';

const props = defineProps<{
  home: string | undefined;
  localHost: string | undefined;
  theme: ThemeName;
  fontFamily?: string | undefined;
  fontSize?: number | undefined;
  gitBranches?: Record<string, GitDirectoryInfo> | undefined;
  handoffs?: Record<string, string> | undefined;
  agentUsage?: Record<string, AgentUsageSnapshot> | undefined;
  paneAgentUsage?: Record<string, AgentUsageSnapshot> | undefined;
}>();
const emit = defineEmits<{
  menu: [paneId: string, position: ContextMenuPosition];
  size: [paneId: string, cols: number, rows: number];
  ptyReady: [paneId: string, ptyId: number];
  attention: [paneId: string, kind: 'bell' | 'notification', message?: string];
  turn: [paneId: string, provider: AgentProvider];
  showUsage: [paneId: string];
  showActivity: [paneId: string];
  exit: [paneId: string];
  close: [paneId: string];
  paste: [paneId: string, text: string];
}>();

const PATH_MAX = 60;

// Git view (changes and history) of the folder of the split whose branch
// badge was clicked.
const git = createGitView(gitClient);
// File browser & formatted Markdown handoff viewer for a split's folder.
const files = createFilesView(filesClient);

function paneFolder(id: string): string {
  return store.panes[id]?.cwd ?? store.panes[id]?.startCwd ?? props.home ?? '';
}

function openDiff(id: string) {
  const cwd = store.panes[id]?.cwd ?? store.panes[id]?.startCwd ?? '';
  const branch = props.gitBranches?.[cwd]?.branch;
  if (cwd && branch) git.open(cwd, branch);
}

function openFiles(id: string) {
  const cwd = paneFolder(id);
  if (!cwd) return;
  files.openBrowser(cwd, props.handoffs?.[cwd]);
}

function openHandoff(id: string) {
  const cwd = paneFolder(id);
  const handoffPath = props.handoffs?.[cwd];
  if (cwd && handoffPath) {
    files.openHandoff(cwd, handoffPath);
  }
}

function openTerminalFile(id: string, target: TerminalLinkEditorTarget) {
  const cwd = paneFolder(id);
  const location =
    target.line !== null
      ? {
          line: target.line,
          ...(target.endLine !== null ? { endLine: target.endLine } : {}),
          ...(target.column !== null ? { column: target.column } : {}),
        }
      : undefined;
  void files.openFileInEditor(cwd, target.path, location, props.handoffs?.[cwd]);
}

async function openFolderInNewWindow(dirPath: string) {
  if (!dirPath) return;
  try {
    await filesClient.openFolderWindow(dirPath);
  } catch (error) {
    errorStore.report(error, 'No se pudo abrir la carpeta en una nueva ventana.');
  }
}

const errorStore = useErrorStore();
const store = useLayoutStore();
const container = useTemplateRef<HTMLDivElement>('container');
const geometry = computed(() => computeGeometry(store.root));
const draggedPaneId = ref<string | null>(null);
// `paneId: null`: the pane goes along that edge of the whole layout.
type DropTarget = { paneId: string; zone: DropZone } | { paneId: null; zone: EdgeZone };
const dropTarget = ref<DropTarget | null>(null);

const pct = (n: number) => `${n * 100}%`;
const paneStyle = (id: string, rect: Rect) => {
  if (store.zoomedPaneId) {
    if (store.zoomedPaneId === id) {
      return { left: '0%', top: '0%', width: '100%', height: '100%', zIndex: 5 };
    }
    return {
      left: pct(rect.x),
      top: pct(rect.y),
      width: pct(rect.width),
      height: pct(rect.height),
      visibility: 'hidden' as const,
      pointerEvents: 'none' as const,
      zIndex: 0,
    };
  }
  return {
    left: pct(rect.x),
    top: pct(rect.y),
    width: pct(rect.width),
    height: pct(rect.height),
  };
};
const previewStyle = (rect: Rect) => ({
  left: pct(rect.x),
  top: pct(rect.y),
  width: pct(rect.width),
  height: pct(rect.height),
});

function dividerStyle({ direction, position, area }: Divider) {
  return direction === 'row'
    ? { left: pct(area.x + area.width * position), top: pct(area.y), height: pct(area.height) }
    : { top: pct(area.y + area.height * position), left: pct(area.x), width: pct(area.width) };
}

function startDrag(divider: Divider, down: PointerEvent) {
  const target = down.currentTarget as HTMLElement;
  bindDividerDrag(target, down.pointerId, (event) => {
    const box = container.value?.getBoundingClientRect();
    if (!box) return;
    const x = (event.clientX - box.left) / box.width;
    const y = (event.clientY - box.top) / box.height;
    store.resize(divider.splitId, ratioAt(divider.area, divider.direction, x, y));
  });
}

function openMenu(paneId: string, event: MouseEvent) {
  store.focus(paneId);
  emit('menu', paneId, contextMenuPosition(event));
}

function paneClasses(paneId: string): Record<string, boolean> {
  const zone = dropTarget.value?.paneId === paneId ? dropTarget.value.zone : undefined;
  const classes: Record<string, boolean> = { active: store.activeId === paneId };
  if (zone) {
    classes['drop-target'] = true;
    classes[`drop-${zone}`] = true;
  }
  return classes;
}

function startPaneDrag(paneId: string, event: DragEvent) {
  draggedPaneId.value = paneId;
  dropTarget.value = null;
  store.focus(paneId);
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('application/x-zu-term-pane', paneId);
  }
}

function endPaneDrag() {
  draggedPaneId.value = null;
  dropTarget.value = null;
}

function dropTargetAt(clientX: number, clientY: number): DropTarget | null {
  const box = container.value?.getBoundingClientRect();
  if (!box || box.width <= 0 || box.height <= 0) return null;
  const edge = layoutEdgeAt(box, clientX, clientY);
  if (edge) return { paneId: null, zone: edge };

  const relX = (clientX - box.left) / box.width;
  const relY = (clientY - box.top) / box.height;
  const hit = geometry.value.panes.find(
    ({ rect }) =>
      relX >= rect.x &&
      relX <= rect.x + rect.width &&
      relY >= rect.y &&
      relY <= rect.y + rect.height,
  );
  if (!hit || hit.id === draggedPaneId.value) return null;
  const zone = dropZoneAt(
    {
      left: box.left + hit.rect.x * box.width,
      top: box.top + hit.rect.y * box.height,
      width: hit.rect.width * box.width,
      height: hit.rect.height * box.height,
    },
    clientX,
    clientY,
  );
  return zone ? { paneId: hit.id, zone } : null;
}

function movedTree(root: LayoutNode, sourceId: string, target: DropTarget): LayoutNode {
  return target.paneId === null
    ? movePaneToEdge(root, sourceId, target.zone, 'preview')
    : movePane(root, sourceId, target.paneId, target.zone, 'preview');
}

function dragOverContainer(event: DragEvent) {
  if (!draggedPaneId.value) return;
  const target = dropTargetAt(event.clientX, event.clientY);
  if (event.dataTransfer) event.dataTransfer.dropEffect = target ? 'move' : 'none';
  dropTarget.value = target;
}

// WebKit may report a null `relatedTarget` while still inside, so only a
// pointer outside the layout clears the target; `dragend` ends the drag.
function dragLeaveContainer(event: DragEvent) {
  const box = container.value?.getBoundingClientRect();
  if (!box) return;
  const inside =
    event.clientX > box.left &&
    event.clientX < box.right &&
    event.clientY > box.top &&
    event.clientY < box.bottom;
  if (!inside) dropTarget.value = null;
}

function dropContainer(event: DragEvent) {
  const sourceId = draggedPaneId.value;
  const target = dropTargetAt(event.clientX, event.clientY) ?? dropTarget.value;
  if (sourceId && target) {
    if (target.paneId === null) store.moveToEdge(sourceId, target.zone);
    else store.move(sourceId, target.paneId, target.zone);
  }
  endPaneDrag();
}

const dropPreviewRect = computed<Rect | null>(() => {
  const sourceId = draggedPaneId.value;
  if (!sourceId || !dropTarget.value) return null;
  const preview = computeGeometry(movedTree(store.root, sourceId, dropTarget.value));
  return preview.panes.find((pane) => pane.id === sourceId)?.rect ?? null;
});
</script>

<template>
  <div
    ref="container"
    class="layout"
    @dragover.prevent="dragOverContainer"
    @dragleave="dragLeaveContainer"
    @drop.prevent="dropContainer"
  >
    <section
      v-for="{ id, rect } in geometry.panes"
      :key="id"
      class="pane"
      :class="paneClasses(id)"
      :style="paneStyle(id, rect)"
      @mousedown="store.focus(id)"
      @contextmenu.prevent="openMenu(id, $event)"
    >
      <PaneHeader
        :title="paneTitle(store.panes[id] ?? {})"
        :command="store.panes[id]?.command"
        :agent-provider="store.panes[id]?.agent?.provider"
        :agent-tone="agentSessionTone(store.panes[id]?.agent)"
        :agent-usage="
          store.panes[id]?.agent
            ? (props.paneAgentUsage?.[id] ?? props.agentUsage?.[store.panes[id]!.agent!.provider])
            : undefined
        "
        :path="shortPath(store.panes[id]?.cwd, props.home, PATH_MAX)"
        :branch="
          props.gitBranches?.[store.panes[id]?.cwd ?? store.panes[id]?.startCwd ?? '']?.branch
        "
        :git-status="
          props.gitBranches?.[store.panes[id]?.cwd ?? store.panes[id]?.startCwd ?? '']?.status
        "
        :handoff-path="props.handoffs?.[store.panes[id]?.cwd ?? store.panes[id]?.startCwd ?? '']"
        :active="store.activeId === id"
        :renaming="store.renamingId === id"
        :attention="store.panes[id]?.attention"
        :alert="store.panes[id]?.alert"
        :can-zoom="geometry.panes.length > 1"
        :zoomed="store.zoomedPaneId === id"
        :draggable="!store.zoomedPaneId"
        :dragging="draggedPaneId === id"
        @start-rename="store.startRename(id)"
        @rename="(name) => store.rename(id, name)"
        @toggle-zoom="store.toggleZoom(id)"
        @close="emit('close', id)"
        @show-diff="openDiff(id)"
        @browse-files="openFiles(id)"
        @show-handoff="openHandoff(id)"
        @show-usage="emit('showUsage', id)"
        @show-activity="emit('showActivity', id)"
        @dragstart="startPaneDrag(id, $event)"
        @dragend="endPaneDrag"
      />
      <TerminalPane
        :pane-id="id"
        :history-id="store.panes[id]?.historyId"
        :start-cwd="store.panes[id]?.startCwd"
        :restore-agent="store.panes[id]?.agent"
        :active="store.activeId === id && store.renamingId !== id"
        :local-host="props.localHost"
        :theme="props.theme"
        :font-family="props.fontFamily"
        :font-size="props.fontSize"
        @cwd="(path) => store.setCwd(id, path)"
        @size="(cols, rows) => emit('size', id, cols, rows)"
        @title="(title) => store.setTitle(id, title)"
        @command="(command) => store.setCommand(id, command)"
        @agent="(agent) => store.setAgent(id, agent)"
        @turn="(provider) => emit('turn', id, provider)"
        @pty-ready="(ptyId) => emit('ptyReady', id, ptyId)"
        @open-file="(target) => openTerminalFile(id, target)"
        @attention="
          (kind, message) => {
            store.markAttention(id, kind, message);
            emit('attention', id, kind, message);
          }
        "
        @focus="store.focus(id)"
        @exit="emit('exit', id)"
        @paste="(text) => emit('paste', id, text)"
      />
    </section>
    <template v-if="!store.zoomedPaneId">
      <div
        v-for="divider in geometry.dividers"
        :key="divider.splitId"
        class="divider"
        :class="divider.direction"
        :style="dividerStyle(divider)"
        @pointerdown.prevent="(event) => startDrag(divider, event)"
      />
    </template>
    <div
      v-if="dropPreviewRect"
      class="drop-preview"
      :class="{ 'drop-center': dropTarget?.zone === 'center' }"
      :style="previewStyle(dropPreviewRect)"
    />
    <GitDiffDialog
      :view="git.state"
      :local="git.local.value"
      :path="shortPath(git.state.cwd, props.home, PATH_MAX)"
      @close="git.close"
      @refresh="git.refresh"
      @select="git.select"
      @load-more="git.loadMore"
    />
    <FileBrowserDialog
      :view="files.state"
      :rows="files.treeRows.value"
      :can-edit="files.canEdit.value"
      :dirty="files.dirty.value"
      :home="props.home"
      @close="files.close"
      @refresh="files.refresh"
      @navigate="files.navigateTo"
      @go-up="files.goUp"
      @toggle-folder="files.toggleFolder"
      @select-file="files.selectFile"
      @toggle-hidden="files.toggleShowHidden"
      @toggle-sidebar="files.toggleSidebar"
      @toggle-markdown-raw="files.toggleMarkdownRaw"
      @toggle-wrap-lines="files.toggleWrapLines"
      @open-handoff="files.openCurrentHandoff"
      @start-edit="files.startEditing"
      @cancel-edit="files.cancelEditing"
      @save-file="void files.saveFile()"
      @force-save-file="void files.saveFile(true)"
      @reload-file="void files.reloadCurrentFile()"
      @open-folder-window="void openFolderInNewWindow($event)"
      @update:draft="files.updateDraft"
      @update:filter="(value) => (files.state.filter = value)"
    />
  </div>
</template>

<style scoped>
.layout {
  position: relative;
  width: 100%;
  height: 100%;
}

.drop-preview {
  position: absolute;
  z-index: 10;
  border: 2px solid var(--accent);
  border-radius: 8px;
  background: var(--accent-alt-soft);
  pointer-events: none;
  transition: all 100ms ease;
}

.drop-preview.drop-center {
  border-style: dashed;
  background: var(--accent-soft);
}

.pane {
  position: absolute;
  display: flex;
  flex-direction: column;
  padding: 4px;
  min-width: 0;
  min-height: 0;
}

.pane::after {
  position: absolute;
  z-index: 3;
  display: none;
  border: 2px solid var(--accent);
  border-radius: 8px;
  background: var(--accent-alt-soft);
  content: '';
  pointer-events: none;
}

.pane.drop-target::after {
  display: block;
}

.pane.drop-center::after {
  top: 25%;
  right: 25%;
  bottom: 25%;
  left: 25%;
  border-style: dashed;
  background: var(--accent-soft);
}

.pane.drop-top::after {
  top: 4px;
  right: 4px;
  left: 4px;
  height: calc(50% - 4px);
}

.pane.drop-right::after {
  top: 4px;
  right: 4px;
  bottom: 4px;
  width: calc(50% - 4px);
}

.pane.drop-bottom::after {
  right: 4px;
  bottom: 4px;
  left: 4px;
  height: calc(50% - 4px);
}

.pane.drop-left::after {
  top: 4px;
  bottom: 4px;
  left: 4px;
  width: calc(50% - 4px);
}

.pane > * {
  border-left: 1px solid var(--border);
  border-right: 1px solid var(--border);
  box-shadow: 0 10px 28px rgba(0, 0, 0, 0.12);
}

.pane > :last-child {
  border-bottom: 1px solid var(--border);
}

.divider {
  position: absolute;
  z-index: 1;
  border-radius: 999px;
  background: var(--border-strong);
  opacity: 0.7;
  transition:
    background 140ms ease,
    opacity 140ms ease;
}

.divider.row {
  width: 6px;
  transform: translateX(-3px);
  cursor: col-resize;
}

.divider.column {
  height: 6px;
  transform: translateY(-3px);
  cursor: row-resize;
}

.divider:hover {
  background: linear-gradient(var(--accent), var(--accent-alt));
  opacity: 1;
}
</style>
