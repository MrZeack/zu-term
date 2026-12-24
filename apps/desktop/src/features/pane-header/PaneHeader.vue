<script setup lang="ts">
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue';
import { UI_DENSITY } from '../../core/ui-density.ts';
import {
  formatUsageBadge,
  formatUsageTooltip,
  usageRingPercent,
  usageTone,
  type AgentUsageSnapshot,
} from '../agent-usage/agent-usage.ts';
import { formatGitStatus, formatGitStatusTooltip, type GitStatusSummary } from '../git/git.ts';
import type { PaneAttention } from '../layout/layout.store.ts';
import { paneGuard, type PaneAlert } from '../activity/activity.ts';
import type { AgentProvider, AgentSessionTone } from '../workspace/agent.ts';

const props = defineProps<{
  title: string;
  command?: string | undefined;
  agentProvider?: AgentProvider | undefined;
  agentTone?: AgentSessionTone | undefined;
  agentUsage?: AgentUsageSnapshot | undefined;
  path: string;
  branch?: string | undefined;
  gitStatus?: GitStatusSummary | undefined;
  handoffPath?: string | undefined;
  active: boolean;
  renaming: boolean;
  attention?: PaneAttention | undefined;
  alert?: PaneAlert | undefined;
  canZoom?: boolean;
  zoomed?: boolean;
  draggable?: boolean;
  dragging?: boolean;
}>();
const emit = defineEmits<{
  rename: [name: string];
  startRename: [];
  toggleZoom: [];
  close: [];
  dragstart: [event: DragEvent];
  dragend: [];
  showDiff: [];
  browseFiles: [];
  showHandoff: [];
  showUsage: [];
  showActivity: [];
}>();

const draft = ref('');
const input = useTemplateRef<HTMLInputElement>('input');
const densityStyle = {
  '--pane-header-height': `${UI_DENSITY.paneHeaderHeight}px`,
  '--pane-title-font-size': `${UI_DENSITY.paneTitleFontSize}px`,
  '--pane-meta-font-size': `${UI_DENSITY.paneMetaFontSize}px`,
};

const gitStatusText = computed(() => formatGitStatus(props.gitStatus));
const usageBadgeText = computed(() => formatUsageBadge(props.agentUsage));
const usageBadgeTone = computed(() => usageTone(props.agentUsage));
const usageBadgeTooltip = computed(() =>
  props.agentProvider ? formatUsageTooltip(props.agentProvider, props.agentUsage) : '',
);
const branchTooltip = computed(() => {
  if (!props.branch) return '';
  const diff = formatGitStatusTooltip(props.gitStatus);
  return diff ? `Rama git: ${props.branch} (${diff})` : `Rama git: ${props.branch}`;
});
const attentionLabel = computed(() => {
  if (!props.attention) return '';
  if (props.attention.kind === 'done') return 'Listo';
  return 'Aviso';
});
const guard = computed(() => paneGuard(props.alert));
// Circumference of the quota ring (r = 5.5).
const RING_LENGTH = 2 * Math.PI * 5.5;
const usageRing = computed(() => usageRingPercent(props.agentUsage));
const usageTitle = computed(() =>
  [`Cuota: ${usageBadgeText.value}`, usageBadgeTooltip.value].filter(Boolean).join('\n'),
);
const attentionTooltip = computed(() => {
  if (!props.attention) return '';
  if (props.attention.kind === 'done') {
    return props.attention.message ? `Terminó: ${props.attention.message}` : 'Comando finalizado';
  }
  return props.attention.message || 'Este split requiere atención';
});

watch(
  () => props.renaming,
  async (renaming) => {
    if (!renaming) return;
    draft.value = props.title;
    await nextTick();
    input.value?.select();
  },
);

const commit = () => emit('rename', draft.value);
</script>

<template>
  <header
    class="pane-header"
    :class="{ active, dragging }"
    :style="densityStyle"
    :draggable="draggable"
    title="Arrastra: borde para reorganizar el grupo, centro para intercambiar"
    @dblclick="emit('startRename')"
    @dragstart="emit('dragstart', $event)"
    @dragend="emit('dragend')"
  >
    <div class="pane-start">
      <button
        v-if="path"
        class="path"
        type="button"
        :title="`${path} · Clic para explorar archivos`"
        draggable="false"
        @dblclick.stop
        @click.stop="emit('browseFiles')"
      >
        {{ path }}
      </button>
      <input
        v-if="renaming"
        ref="input"
        v-model="draft"
        class="title-input"
        maxlength="80"
        autocapitalize="off"
        autocorrect="off"
        spellcheck="false"
        aria-label="Nombre del split"
        draggable="false"
        @keydown.enter.prevent="commit"
        @keydown.esc.prevent="emit('rename', title)"
        @blur="commit"
      />
      <h2 v-else class="title" :title="title">{{ title }}</h2>
    </div>
    <div class="pane-end">
      <span v-if="command" class="command-badge" :class="agentTone && `agent-${agentTone}`">
        <span class="command-dot" aria-hidden="true" />
        {{ command }}
      </span>
      <span v-if="!command && attention" class="attention-badge" :title="attentionTooltip">
        <span class="attention-dot" aria-hidden="true" />
        {{ attentionLabel }}
      </span>
      <button
        v-if="branch"
        class="branch-badge"
        type="button"
        :title="`${branchTooltip} · Clic para ver el diff`"
        draggable="false"
        @dblclick.stop
        @click.stop="emit('showDiff')"
      >
        <span class="branch-icon" aria-hidden="true">⎇</span>
        <span class="branch-name">{{ branch }}</span>
        <span v-if="gitStatusText" class="branch-status">{{ gitStatusText }}</span>
      </button>
    </div>
    <div class="pane-tools">
      <button
        v-if="agentProvider"
        class="pane-icon pane-usage"
        :class="`usage-${usageBadgeTone}`"
        type="button"
        :title="usageTitle"
        :aria-label="`Cuota del agente: ${usageBadgeText}`"
        draggable="false"
        @dblclick.stop
        @click.stop="emit('showUsage')"
      >
        <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
          <circle class="ring-track" cx="8" cy="8" r="5.5" />
          <circle
            v-if="usageRing !== null"
            class="ring-fill"
            cx="8"
            cy="8"
            r="5.5"
            :stroke-dasharray="`${(usageRing / 100) * RING_LENGTH} ${RING_LENGTH}`"
          />
        </svg>
      </button>
      <button
        v-if="handoffPath"
        class="pane-icon handoff-badge"
        type="button"
        :title="`Ver .handoff.md formateado (${handoffPath})`"
        aria-label="Ver handoff"
        draggable="false"
        @dblclick.stop
        @click.stop="emit('showHandoff')"
      >
        <svg
          width="12"
          height="12"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M4 1.75h5L12.25 5v9.25H4Z" />
          <path d="M9 1.75V5h3.25M6.25 8.5h3.5M6.25 11h3.5" />
        </svg>
      </button>
      <button
        class="pane-icon pane-guard"
        :class="`guard-${guard.tone}`"
        type="button"
        :title="guard.tooltip"
        :aria-label="guard.ariaLabel"
        draggable="false"
        @dblclick.stop
        @click.stop="emit('showActivity')"
      >
        <svg
          width="12"
          height="12"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M8 1.75 2.75 3.75v4c0 3.1 2.2 5.35 5.25 6.5 3.05-1.15 5.25-3.4 5.25-6.5v-4Z" />
          <path v-if="guard.count > 0" d="M8 5v3.5M8 10.9v.1" />
        </svg>
        <span v-if="guard.count > 0" class="guard-count" aria-hidden="true">
          {{ guard.count > 99 ? '99+' : guard.count }}
        </span>
      </button>
      <button
        class="pane-files"
        type="button"
        aria-label="Explorar archivos"
        title="Explorar carpetas y archivos de este split"
        draggable="false"
        @dblclick.stop
        @click.stop="emit('browseFiles')"
      >
        <svg
          width="12"
          height="12"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path
            d="M2 4.5A1.5 1.5 0 0 1 3.5 3h3l1.5 1.5h4.5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5v-7Z"
          />
        </svg>
      </button>
      <button
        v-if="canZoom || zoomed"
        class="pane-zoom"
        :class="{ active: zoomed }"
        type="button"
        :aria-label="zoomed ? 'Restaurar distribución de splits' : 'Maximizar split'"
        :title="
          zoomed
            ? 'Restaurar splits (⌘⇧↵ / Ctrl+Shift+Enter)'
            : 'Maximizar split (⌘⇧↵ / Ctrl+Shift+Enter)'
        "
        draggable="false"
        @click.stop="emit('toggleZoom')"
      >
        <span aria-hidden="true">{{ zoomed ? '⤡' : '⤢' }}</span>
      </button>
      <button
        class="pane-close"
        type="button"
        aria-label="Cerrar split"
        title="Cerrar split"
        draggable="false"
        @click.stop="emit('close')"
      >
        <span aria-hidden="true">×</span>
      </button>
    </div>
  </header>
</template>

<style scoped>
.pane-header {
  position: relative;
  container-type: inline-size;
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: var(--pane-header-height);
  padding: 4px 8px 5px;
  background: var(--header-bg);
  border-bottom: 1px solid var(--border);
  user-select: none;
  min-width: 0;
  cursor: grab;
}

.pane-header.dragging {
  cursor: grabbing;
  opacity: 0.6;
}

.pane-header::after {
  position: absolute;
  right: 0;
  bottom: -1px;
  left: 0;
  height: 2px;
  background: linear-gradient(90deg, var(--accent), var(--accent-alt));
  content: '';
  opacity: 0;
  transition: opacity 140ms ease;
}

.pane-header.active::after {
  opacity: 1;
}

.title,
.title-input {
  margin: 0;
  font-size: var(--pane-title-font-size);
  font-weight: 750;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  flex-shrink: 1;
  min-width: 0;
}

.pane-start,
.pane-end {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.pane-start {
  flex: 1 1 auto;
}

.pane-end {
  flex: 0 1 auto;
  max-width: 55%;
  margin-left: auto;
}

.command-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  flex: 0 0 auto;
  max-width: 100%;
  padding: 3px 6px;
  border: 1px solid var(--accent-alt-border);
  border-radius: 999px;
  color: var(--accent-alt);
  background: var(--accent-alt-soft);
  font-family: Menlo, monospace;
  font-size: var(--pane-meta-font-size);
  font-weight: 700;
  letter-spacing: 0.01em;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.command-badge.agent-with-id {
  color: var(--agent-with-id);
}

.command-badge.agent-without-id {
  color: var(--agent-without-id);
}

.branch-badge {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex: 0 1 auto;
  max-width: 100%;
  padding: 2px 6px;
  border: 1px solid var(--accent-border);
  border-radius: 999px;
  color: var(--accent);
  background: var(--accent-soft);
  font-family: Menlo, monospace;
  font-size: var(--pane-meta-font-size);
  font-weight: 700;
  letter-spacing: 0.01em;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  cursor: pointer;
}

.branch-badge:hover,
.branch-badge:focus-visible {
  border-color: var(--accent);
  color: var(--text);
}

.branch-badge:focus-visible {
  outline: 2px solid var(--accent-alt);
  outline-offset: 1px;
}

.branch-icon {
  font-size: 11px;
  line-height: 1;
  opacity: 0.85;
}

.branch-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.branch-status {
  padding-left: 2px;
  font-size: 8px;
  font-weight: 800;
  letter-spacing: 0.02em;
  opacity: 0.9;
}

.command-dot {
  width: 5px;
  height: 5px;
  flex: 0 0 auto;
  border-radius: 50%;
  background: var(--accent-alt);
  box-shadow: 0 0 0 2px var(--accent-alt-soft);
}

.attention-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  flex: 0 0 auto;
  padding: 2px 6px;
  border: 1px solid rgba(255, 198, 92, 0.45);
  border-radius: 999px;
  color: #ffd479;
  background: rgba(255, 198, 92, 0.14);
  font-family: Menlo, monospace;
  font-size: var(--pane-meta-font-size);
  font-weight: 700;
  white-space: nowrap;
}

.attention-dot {
  width: 5px;
  height: 5px;
  flex: 0 0 auto;
  border-radius: 50%;
  background: #ffd479;
  box-shadow: 0 0 0 2px rgba(255, 198, 92, 0.25);
}

.title-input {
  flex: 1;
  color: var(--text);
  background: var(--pane-bg);
  border: 1px solid var(--accent);
  border-radius: 6px;
  padding: 4px 7px;
  font-family: inherit;
}

.path {
  flex: 0 1 auto;
  padding: 1px 4px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: var(--muted);
  font-size: var(--pane-meta-font-size);
  font-family: Menlo, monospace;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
  max-width: 50%;
  cursor: pointer;
  transition:
    background 140ms ease,
    color 140ms ease;
}

.path:hover,
.path:focus-visible {
  background: var(--accent-soft);
  color: var(--text);
}

.path:focus-visible {
  outline: 2px solid var(--accent-alt);
  outline-offset: 1px;
}

.pane-icon,
.pane-files,
.pane-zoom,
.pane-close {
  position: relative;
  display: inline-grid;
  flex: 0 0 auto;
  place-items: center;
  width: 20px;
  height: 20px;
  padding: 0;
  border: 1px solid transparent;
  border-radius: 6px;
  color: var(--muted);
  background: transparent;
  cursor: pointer;
  font: inherit;
  font-size: 15px;
  line-height: 1;
  transition:
    border-color 140ms ease,
    color 140ms ease,
    background 140ms ease;
}

.pane-zoom {
  font-size: 11px;
}

.pane-zoom.active {
  border-color: var(--accent-border);
  color: var(--accent);
  background: var(--accent-soft);
}

.pane-icon:hover,
.pane-files:hover,
.pane-zoom:hover,
.pane-close:hover {
  border-color: var(--accent-alt-border);
  color: var(--text);
  background: var(--accent-alt-soft);
}

.pane-icon:focus-visible,
.pane-files:focus-visible,
.pane-zoom:focus-visible,
.pane-close:focus-visible {
  outline: 2px solid var(--accent-alt);
  outline-offset: 2px;
}

.ring-track,
.ring-fill {
  fill: none;
  stroke-width: 2.25;
}

.ring-track {
  stroke: currentColor;
  opacity: 0.3;
}

.ring-fill {
  stroke: currentColor;
  stroke-linecap: round;
  transform: rotate(-90deg);
  transform-origin: 8px 8px;
}

.pane-usage.usage-ok {
  color: #00ca91;
}

.pane-usage.usage-warn {
  color: #ffd479;
}

.pane-usage.usage-critical {
  color: #ff9aa2;
}

.handoff-badge {
  color: #00ca91;
}

.pane-guard.guard-high,
.pane-guard.guard-critical {
  color: var(--danger, #ff8c8c);
}

.pane-guard.guard-critical {
  border-color: var(--danger, #ff8c8c);
  background: rgba(255, 140, 140, 0.14);
}

.guard-count {
  position: absolute;
  top: -5px;
  right: -6px;
  min-width: 13px;
  height: 13px;
  padding: 0 3px;
  border-radius: 999px;
  color: #1a0b0b;
  background: var(--danger, #ff8c8c);
  font-size: 9px;
  font-weight: 800;
  line-height: 13px;
  text-align: center;
}

/* Icons stay together; in narrow splits the secondary ones go first so the
   guard and close are always reachable. */
.pane-tools {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 2px;
}

@container (max-width: 150px) {
  .pane-usage,
  .handoff-badge {
    display: none;
  }
}

@container (max-width: 105px) {
  .pane-files,
  .pane-zoom {
    display: none;
  }
}
</style>
