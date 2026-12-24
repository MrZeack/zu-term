<script setup lang="ts">
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue';
import {
  MODEL_RULE,
  activityDetails,
  allowInputFor,
  allowedLabel,
  canAllow,
  describeAllowEntry,
  formatActivityTime,
  severityLabel,
  summarizeActivity,
  type ActivityItem,
  type AllowEntry,
  type AllowInput,
  type AllowScope,
} from './activity.ts';

const props = defineProps<{
  visible: boolean;
  title: string;
  /// Whether the items are one split's or the whole window's.
  scope: 'pane' | 'window';
  /// Opened from a split: offers switching between it and the window.
  canScopePane: boolean;
  /// Items of the scope, newest first, before the risk filter.
  items: ActivityItem[];
  paneTitles: Record<number, string>;
  onlyRisky: boolean;
  loading: boolean;
  error?: string | undefined;
  allowlist: AllowEntry[];
}>();

const emit = defineEmits<{
  close: [];
  refresh: [];
  toggleRisky: [];
  configure: [];
  scope: [scope: 'pane' | 'window'];
  allow: [input: AllowInput];
  unallow: [id: number];
}>();

const closeButton = useTemplateRef<HTMLButtonElement>('closeButton');
const expanded = ref(new Set<number>());
/// Per expanded command: how narrowly to allow it.
const allowScopes = ref<Record<number, AllowScope>>({});

watch(
  () => props.visible,
  (visible) => {
    if (!visible) return;
    expanded.value = new Set();
    allowScopes.value = {};
    void nextTick(() => closeButton.value?.focus());
  },
);

const summary = computed(() => summarizeActivity(props.items));
const shown = computed(() =>
  props.onlyRisky ? props.items.filter((item) => item.risk !== null) : props.items,
);

function paneOf(item: ActivityItem): string | undefined {
  return item.pty === null ? undefined : props.paneTitles[item.pty];
}

function toggle(item: ActivityItem) {
  const next = new Set(expanded.value);
  if (next.has(item.id)) next.delete(item.id);
  else next.add(item.id);
  expanded.value = next;
  allowScopes.value[item.id] ??= {
    agent: item.agent !== null,
    folder: item.cwd !== null,
    exact: item.risk?.rule === MODEL_RULE,
  };
}

function allow(item: ActivityItem) {
  const scope = allowScopes.value[item.id];
  const input = scope && allowInputFor(item, scope);
  if (input) emit('allow', input);
}

function badge(item: ActivityItem): { tone: string; text: string } {
  if (item.blocked) return { tone: 'critical', text: 'Bloqueado' };
  if (item.risk) return { tone: item.risk.severity, text: severityLabel(item.risk.severity) };
  if (item.allowed) return { tone: 'allowed', text: 'Permitido' };
  return { tone: 'none', text: 'OK' };
}
</script>

<template>
  <div
    v-if="visible"
    class="modal-backdrop"
    role="presentation"
    @click.self="emit('close')"
    @keydown.esc="emit('close')"
  >
    <section
      class="activity-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="activity-dialog-title"
    >
      <header class="activity-head">
        <div>
          <span class="dialog-kicker">COMANDOS</span>
          <h2 id="activity-dialog-title">{{ title }}</h2>
        </div>
        <div class="activity-tools">
          <div v-if="canScopePane" class="scope-switch" role="group" aria-label="Alcance">
            <button
              type="button"
              :aria-pressed="scope === 'pane'"
              :class="{ active: scope === 'pane' }"
              @click="emit('scope', 'pane')"
            >
              Este split
            </button>
            <button
              type="button"
              :aria-pressed="scope === 'window'"
              :class="{ active: scope === 'window' }"
              @click="emit('scope', 'window')"
            >
              Toda la ventana
            </button>
          </div>
          <label class="activity-toggle">
            <input type="checkbox" :checked="!onlyRisky" @change="emit('toggleRisky')" />
            Ver todos
          </label>
          <button
            class="dialog-button"
            type="button"
            title="Configurar el modelo que revisa los comandos"
            @click="emit('configure')"
          >
            Modelo…
          </button>
          <button class="dialog-button" type="button" :disabled="loading" @click="emit('refresh')">
            Actualizar
          </button>
          <button
            ref="closeButton"
            class="dialog-button dialog-button--quiet"
            type="button"
            @click="emit('close')"
          >
            Cerrar
          </button>
        </div>
      </header>

      <dl class="summary" aria-label="Resumen">
        <div class="summary-card summary-critical">
          <dt>Críticos</dt>
          <dd>{{ summary.critical }}</dd>
        </div>
        <div class="summary-card summary-high">
          <dt>Peligrosos</dt>
          <dd>{{ summary.high }}</dd>
        </div>
        <div class="summary-card summary-warn">
          <dt>Avisos</dt>
          <dd>{{ summary.warn }}</dd>
        </div>
        <div class="summary-card">
          <dt>Permitidos</dt>
          <dd>{{ summary.allowed }}</dd>
        </div>
        <div class="summary-card">
          <dt>Total</dt>
          <dd>{{ summary.total }}</dd>
        </div>
      </dl>

      <p v-if="error" class="activity-error" role="alert">{{ error }}</p>
      <p v-else-if="loading && items.length === 0" class="activity-empty">Cargando…</p>
      <p v-else-if="shown.length === 0" class="activity-empty">
        {{
          onlyRisky
            ? 'Sin comandos peligrosos ni avisos. Activa «Ver todos» para ver el resto.'
            : 'Aún no hay comandos registrados.'
        }}
      </p>
      <ol v-else class="activity-list">
        <li
          v-for="item in shown"
          :key="item.id"
          class="activity-item"
          :class="item.risk && `risk-${item.risk.severity}`"
        >
          <button
            class="activity-row"
            type="button"
            :aria-expanded="expanded.has(item.id)"
            @click="toggle(item)"
          >
            <time :datetime="item.ts">{{ formatActivityTime(item.ts) }}</time>
            <span class="activity-badge" :class="`badge-${badge(item).tone}`">
              {{ badge(item).text }}
            </span>
            <span v-if="scope === 'window' && paneOf(item)" class="activity-pane">
              {{ paneOf(item) }}
            </span>
            <span v-if="item.agent" class="activity-agent">{{ item.agent }}</span>
            <code class="activity-command-line">{{ item.command }}</code>
          </button>
          <div v-if="expanded.has(item.id)" class="activity-details">
            <code class="activity-command">{{ item.command }}</code>
            <dl>
              <template v-for="[label, value] in activityDetails(item, paneOf(item))" :key="label">
                <dt>{{ label }}</dt>
                <dd>{{ value }}</dd>
              </template>
            </dl>
            <form
              v-if="canAllow(item) && allowScopes[item.id]"
              class="allow-form"
              @submit.prevent="allow(item)"
            >
              <span class="allow-title">Permitir</span>
              <label v-if="item.agent">
                <input v-model="allowScopes[item.id]!.agent" type="checkbox" />
                solo {{ item.agent }}
              </label>
              <label v-if="item.cwd">
                <input v-model="allowScopes[item.id]!.folder" type="checkbox" />
                solo en esta carpeta
              </label>
              <label>
                <input
                  v-model="allowScopes[item.id]!.exact"
                  type="checkbox"
                  :disabled="item.risk?.rule === MODEL_RULE"
                />
                solo este comando exacto
              </label>
              <button class="dialog-button" type="submit">
                {{
                  item.risk?.rule === MODEL_RULE ? 'Permitir este comando' : 'Permitir esta regla'
                }}
              </button>
            </form>
          </div>
        </li>
      </ol>
      <details v-if="allowlist.length > 0" class="allowlist">
        <summary>Permitidos ({{ allowlist.length }})</summary>
        <ul>
          <li v-for="entry in allowlist" :key="entry.id">
            <div>
              <span>{{ describeAllowEntry(entry) }}</span>
              <code v-if="entry.command">{{ entry.command }}</code>
              <small v-if="entry.reason">{{ entry.reason }}</small>
            </div>
            <button class="dialog-button" type="button" @click="emit('unallow', entry.id)">
              Quitar
            </button>
          </li>
        </ul>
      </details>
      <p class="activity-note">
        Secretos censurados antes de guardar. {{ allowedLabel('own-credential') }}: solo cuando el
        propio proceso del agente lee su sesión del llavero. Permitir una regla no oculta las demás
        que rompa el mismo comando.
      </p>
    </section>
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  z-index: 14;
  inset: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  place-items: center;
  padding: 20px;
  background: rgba(4, 9, 12, 0.72);
  backdrop-filter: blur(6px);
}

.activity-dialog {
  display: flex;
  flex-direction: column;
  width: min(900px, 100%);
  max-height: min(84vh, 800px);
  padding: 22px;
  border: 1px solid var(--border-strong);
  border-radius: 16px;
  background: var(--header-bg);
  box-shadow: 0 24px 80px rgba(0, 0, 0, 0.45);
}

.activity-head {
  display: flex;
  flex-wrap: wrap;
  gap: 12px 16px;
  justify-content: space-between;
  align-items: flex-start;
}

.dialog-kicker {
  color: var(--accent);
  font-size: 10px;
  font-weight: 800;
  letter-spacing: 0.14em;
}

.activity-head h2 {
  margin: 6px 0 0;
  font-size: 19px;
}

.activity-empty,
.activity-note {
  margin: 0;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.5;
}

.activity-empty {
  padding: 24px 0;
  text-align: center;
}

.activity-note {
  margin-top: 10px;
  font-size: 10px;
}

.activity-tools {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}

.scope-switch {
  display: inline-flex;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  overflow: hidden;
}

.scope-switch button {
  padding: 6px 10px;
  border: 0;
  color: var(--muted);
  background: transparent;
  font-size: 12px;
  cursor: pointer;
}

.scope-switch button.active {
  color: var(--text);
  background: var(--accent-soft);
}

.activity-toggle {
  display: inline-flex;
  gap: 6px;
  align-items: center;
  color: var(--muted);
  font-size: 12px;
}

.dialog-button {
  padding: 7px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  color: var(--text);
  background: transparent;
  font-size: 12px;
  cursor: pointer;
}

.dialog-button:hover,
.dialog-button:focus-visible {
  border-color: var(--accent-border);
}

.dialog-button--quiet {
  color: var(--muted);
}

.summary {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: 8px;
  margin: 14px 0 0;
}

.summary-card {
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--pane-bg);
}

.summary-card dt {
  color: var(--muted);
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.06em;
  text-transform: uppercase;
}

.summary-card dd {
  margin: 2px 0 0;
  color: var(--text);
  font-size: 20px;
  font-weight: 800;
}

.summary-critical dd,
.summary-high dd {
  color: var(--danger, #ff8c8c);
}

.summary-warn dd {
  color: var(--warning);
}

.activity-error {
  margin: 12px 0 0;
  color: var(--danger, #ff8c8c);
  font-size: 12px;
}

.activity-list {
  margin: 12px 0 0;
  padding: 0;
  overflow: auto;
  list-style: none;
}

.activity-item {
  border-left: 3px solid transparent;
  border-bottom: 1px solid var(--border);
}

.activity-item.risk-warn {
  border-left-color: var(--warning);
}

.activity-item.risk-high,
.activity-item.risk-critical {
  border-left-color: var(--danger, #ff8c8c);
  background: rgba(255, 140, 140, 0.06);
}

.activity-row {
  display: flex;
  gap: 8px;
  align-items: center;
  width: 100%;
  padding: 7px 10px;
  border: 0;
  color: var(--muted);
  background: transparent;
  font-size: 11px;
  text-align: left;
  cursor: pointer;
}

.activity-row:hover,
.activity-row:focus-visible {
  background: var(--accent-soft);
}

.activity-row time {
  flex-shrink: 0;
  font-family: Menlo, monospace;
}

.activity-badge,
.activity-pane,
.activity-agent {
  flex-shrink: 0;
  padding: 1px 6px;
  border: 1px solid var(--border-strong);
  border-radius: 4px;
}

.badge-critical,
.badge-high {
  border-color: var(--danger, #ff8c8c);
  color: var(--danger, #ff8c8c);
  font-weight: 700;
}

.badge-warn {
  border-color: var(--warning);
  color: var(--warning);
}

.badge-allowed {
  color: var(--ok);
}

.activity-agent {
  color: var(--accent);
}

.activity-command-line {
  min-width: 0;
  overflow: hidden;
  color: var(--text);
  font-family: Menlo, monospace;
  font-size: 12px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.activity-details {
  display: grid;
  gap: 8px;
  padding: 2px 10px 10px 18px;
}

.activity-command {
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 8px;
  color: var(--text);
  background: var(--pane-bg);
  font-family: Menlo, monospace;
  font-size: 12px;
  white-space: pre-wrap;
  word-break: break-all;
}

.activity-details dl {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 3px 12px;
  margin: 0;
  font-size: 11px;
}

.activity-details dt {
  color: var(--muted);
}

.allow-form {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 12px;
  align-items: center;
  padding-top: 6px;
  border-top: 1px dashed var(--border);
  color: var(--muted);
  font-size: 11px;
}

.allow-form label {
  display: inline-flex;
  gap: 5px;
  align-items: center;
}

.allow-title {
  color: var(--text);
  font-weight: 700;
}

.allowlist {
  margin-top: 10px;
  color: var(--muted);
  font-size: 12px;
}

.allowlist summary {
  cursor: pointer;
}

.allowlist ul {
  max-height: 180px;
  margin: 6px 0 0;
  padding: 0;
  overflow: auto;
  list-style: none;
}

.allowlist li {
  display: flex;
  gap: 10px;
  align-items: center;
  justify-content: space-between;
  padding: 6px 0;
  border-bottom: 1px solid var(--border);
}

.allowlist li div {
  display: grid;
  min-width: 0;
  gap: 2px;
}

.allowlist li span {
  color: var(--text);
}

.allowlist code {
  overflow: hidden;
  font-family: Menlo, monospace;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.activity-details dd {
  margin: 0;
  color: var(--text);
  word-break: break-word;
}
</style>
