<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from 'vue';
import type { AgentProvider } from '../workspace/agent.ts';
import {
  formatPercent,
  formatResetRelative,
  type AgentUsageSnapshot,
  type ClaudeHookStatus,
} from './agent-usage.ts';

const props = defineProps<{
  visible: boolean;
  provider: AgentProvider | null;
  snapshot: AgentUsageSnapshot | undefined;
  busy: boolean;
  error?: string | undefined;
  claudeHook?: ClaudeHookStatus | undefined;
}>();

const emit = defineEmits<{
  close: [];
  refresh: [];
  installClaudeHook: [];
  uninstallClaudeHook: [];
  queryKiro: [];
  readKiroScreen: [];
}>();

const PROVIDER_LABELS: Record<AgentProvider, string> = {
  antigravity: 'Antigravity (agy)',
  codex: 'Codex CLI',
  claude: 'Claude Code',
  muse: 'Muse Code',
  kiro: 'Kiro CLI',
};

const providerLabel = computed(() => (props.provider ? PROVIDER_LABELS[props.provider] : 'Agente'));

const updatedLabel = computed(() => {
  const iso = props.snapshot?.updatedAt;
  if (!iso) return '';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return '';
  return date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
});

function barTone(usedPercent: number): string {
  if (usedPercent >= 90) return 'bar-critical';
  if (usedPercent >= 75) return 'bar-warn';
  return 'bar-ok';
}

function onKeydown(event: KeyboardEvent) {
  if (props.visible && event.key === 'Escape') {
    event.preventDefault();
    emit('close');
  }
}

onMounted(() => window.addEventListener('keydown', onKeydown));
onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown));
</script>

<template>
  <div v-if="visible" class="modal-backdrop" role="presentation" @click.self="emit('close')">
    <section
      class="usage-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="usage-dialog-title"
    >
      <header class="usage-header">
        <div>
          <span class="dialog-kicker">USO Y CUOTA DEL AGENTE</span>
          <div class="title-row">
            <h2 id="usage-dialog-title">{{ providerLabel }}</h2>
            <span v-if="snapshot?.plan" class="plan-pill">{{ snapshot.plan }}</span>
          </div>
        </div>
        <button
          class="dialog-button dialog-button--quiet"
          type="button"
          :disabled="busy"
          @click="emit('refresh')"
        >
          {{ busy ? 'Consultando…' : 'Actualizar' }}
        </button>
      </header>

      <div v-if="snapshot?.windows.length" class="windows-list">
        <article v-for="win in snapshot.windows" :key="win.id" class="window-card">
          <div class="window-top">
            <strong class="window-label">{{ win.label }}</strong>
            <span v-if="win.resetsAt" class="window-reset" :title="win.resetsAt">
              Renueva {{ formatResetRelative(win.resetsAt) }}
            </span>
          </div>
          <div
            class="progress-track"
            role="progressbar"
            :aria-valuenow="Math.round(win.usedPercent)"
            aria-valuemin="0"
            aria-valuemax="100"
            :aria-label="`${win.label}: ${formatPercent(win.usedPercent)} usado`"
          >
            <div
              class="progress-fill"
              :class="barTone(win.usedPercent)"
              :style="{ width: `${Math.min(100, Math.max(0, win.usedPercent))}%` }"
            />
          </div>
          <div class="window-metrics">
            <span class="metric-used"
              >Usado: <strong>{{ formatPercent(win.usedPercent) }}</strong></span
            >
            <span class="metric-rem"
              >Queda: <strong>{{ formatPercent(win.remainingPercent) }}</strong></span
            >
          </div>
          <p v-if="win.detail" class="window-detail">{{ win.detail }}</p>
        </article>
      </div>

      <p v-if="snapshot?.note" class="usage-note">{{ snapshot.note }}</p>
      <p v-else-if="!snapshot && busy" class="usage-note">Consultando cuota…</p>

      <section v-if="provider === 'claude'" class="provider-box">
        <template v-if="!claudeHook?.installed">
          <p class="provider-copy">
            Claude Code solo expone sus límites de 5 h y 7 días mediante su hook oficial
            <code>statusLine</code>. Activarlo guarda un script mínimo en
            <code>~/.config/zu-term</code> y actualiza
            <code>~/.claude/settings.json</code> preservando cualquier
            <code>statusLine</code> previo (sin leer credenciales ni tokens).
          </p>
          <button
            class="dialog-button dialog-button--primary"
            type="button"
            :disabled="busy"
            @click="emit('installClaudeHook')"
          >
            Activar hook statusLine de Claude
          </button>
        </template>
        <div v-else class="hook-active-row">
          <span class="hook-status">Hook oficial <code>statusLine</code> activo</span>
          <button
            class="dialog-button dialog-button--quiet"
            type="button"
            :disabled="busy"
            @click="emit('uninstallClaudeHook')"
          >
            Desactivar hook
          </button>
        </div>
      </section>

      <section v-if="provider === 'kiro'" class="provider-box">
        <p class="provider-copy">
          <code>kiro-cli</code> solo muestra créditos mediante el comando interactivo
          <code>/usage</code>. Puedes enviarlo a este panel o leer un <code>/usage</code> que ya
          esté visible en la terminal.
        </p>
        <div class="provider-actions">
          <button
            class="dialog-button dialog-button--primary"
            type="button"
            :disabled="busy"
            @click="emit('queryKiro')"
          >
            Consultar /usage en terminal
          </button>
          <button
            class="dialog-button dialog-button--quiet"
            type="button"
            :disabled="busy"
            @click="emit('readKiroScreen')"
          >
            Leer pantalla
          </button>
        </div>
      </section>

      <p v-if="error" class="usage-error" role="alert">{{ error }}</p>

      <footer class="usage-footer">
        <span class="updated-at">
          <template v-if="updatedLabel">Actualizado: {{ updatedLabel }}</template>
        </span>
        <button class="dialog-button dialog-button--quiet" type="button" @click="emit('close')">
          Cerrar
        </button>
      </footer>
    </section>
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  z-index: 20;
  inset: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  place-items: center;
  padding: 20px;
  background: rgba(4, 9, 12, 0.72);
  backdrop-filter: blur(6px);
}

.usage-dialog {
  width: min(460px, 100%);
  padding: 20px 22px;
  border: 1px solid var(--border-strong);
  border-radius: 16px;
  background: var(--header-bg);
  color: var(--text);
  box-shadow: 0 24px 80px rgba(0, 0, 0, 0.45);
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.usage-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
}

.dialog-kicker {
  display: block;
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.08em;
  color: var(--accent);
}

.title-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 2px;
}

.title-row h2 {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
}

.plan-pill {
  padding: 2px 8px;
  border-radius: 999px;
  border: 1px solid var(--accent-border);
  background: var(--accent-soft);
  color: var(--accent);
  font-size: 11px;
  font-weight: 700;
}

.windows-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.window-card {
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--pane-bg);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.window-top {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.window-label {
  font-size: 12px;
  font-weight: 700;
}

.window-reset {
  font-size: 11px;
  color: var(--muted);
  font-family: Menlo, monospace;
}

.progress-track {
  height: 7px;
  border-radius: 999px;
  background: rgba(148, 163, 184, 0.18);
  overflow: hidden;
}

.progress-fill {
  height: 100%;
  border-radius: 999px;
  transition: width 220ms ease;
}

.bar-ok {
  background: #00ca91;
}

.bar-warn {
  background: #f5b942;
}

.bar-critical {
  background: #f05a65;
}

.window-metrics {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
  font-family: Menlo, monospace;
}

.metric-used {
  color: var(--muted);
}

.metric-used strong {
  color: var(--text);
}

.metric-rem {
  color: var(--muted);
}

.metric-rem strong {
  color: #00ca91;
}

.window-detail {
  margin: 0;
  font-size: 11px;
  color: var(--muted);
}

.usage-note {
  margin: 0;
  padding: 9px 11px;
  border-radius: 10px;
  background: var(--pane-bg);
  border: 1px solid var(--border);
  font-size: 12px;
  color: var(--muted);
  line-height: 1.45;
}

.provider-box {
  padding: 11px 12px;
  border-radius: 10px;
  border: 1px solid var(--border);
  background: var(--pane-bg);
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.provider-copy {
  margin: 0;
  font-size: 12px;
  color: var(--muted);
  line-height: 1.45;
}

.provider-copy code,
.hook-status code {
  font-family: Menlo, monospace;
  font-size: 11px;
  color: var(--text);
}

.provider-actions,
.hook-active-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px;
}

.hook-status {
  font-size: 12px;
  color: #00ca91;
}

.usage-error {
  margin: 0;
  padding: 8px 10px;
  border-radius: 8px;
  background: rgba(240, 90, 101, 0.14);
  border: 1px solid rgba(240, 90, 101, 0.4);
  color: #ff9aa2;
  font-size: 12px;
}

.usage-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding-top: 2px;
}

.updated-at {
  font-size: 11px;
  color: var(--muted);
  font-family: Menlo, monospace;
}

.dialog-button {
  padding: 6px 12px;
  border-radius: 8px;
  border: 1px solid var(--border-strong);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}

.dialog-button:disabled {
  opacity: 0.55;
  cursor: default;
}

.dialog-button--primary {
  background: var(--accent);
  border-color: var(--accent);
  color: #041016;
}

.dialog-button--quiet {
  background: transparent;
  color: var(--text);
}

.dialog-button--quiet:hover:not(:disabled) {
  background: var(--accent-soft);
}
</style>
