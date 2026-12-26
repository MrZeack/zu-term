<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue';
import {
  APPROVAL_ARM_MS,
  canConfirmApproval,
  startApproval,
  type PendingApproval,
  type RemoteStatus,
} from './remote.ts';

const props = defineProps<{
  visible: boolean;
  status: RemoteStatus;
  busy: boolean;
  error?: string | undefined;
}>();

const emit = defineEmits<{
  close: [];
  connect: [payload: { serverUrl: string; deviceToken: string; keepAwake: boolean }];
  disconnect: [];
  toggleKeepAwake: [keepAwake: boolean];
  authorize: [fingerprint: string, allow: boolean];
  revoke: [fingerprint: string];
}>();

const serverUrl = ref(props.status.serverUrl);
const deviceToken = ref('');
const keepAwake = ref(props.status.keepAwake);

watch(
  () => props.visible,
  (visible) => {
    if (visible) {
      serverUrl.value = props.status.serverUrl;
      deviceToken.value = '';
      keepAwake.value = props.status.keepAwake;
    }
  },
);

watch(
  () => props.status.keepAwake,
  (next) => {
    keepAwake.value = next;
  },
);

// Approving a phone takes two steps: "Aprobar" freezes one fingerprint and
// shows it alone; "Confirmar" works only after APPROVAL_ARM_MS.
const approval = ref<PendingApproval | null>(null);
const approvalArmed = ref(false);
let armTimer: ReturnType<typeof setTimeout> | undefined;

function cancelApproval() {
  clearTimeout(armTimer);
  approval.value = null;
  approvalArmed.value = false;
}

function onApprove(fingerprint: string) {
  cancelApproval();
  approval.value = startApproval(fingerprint, Date.now());
  armTimer = setTimeout(() => {
    approvalArmed.value = true;
  }, APPROVAL_ARM_MS);
}

function onConfirmApproval() {
  if (
    !approval.value ||
    !canConfirmApproval(approval.value, props.status.pendingClients, Date.now())
  ) {
    return;
  }
  emit('authorize', approval.value.fingerprint, true);
  cancelApproval();
}

watch(
  () => [props.visible, props.status.pendingClients] as const,
  ([visible, pending]) => {
    if (!visible || (approval.value && !pending.includes(approval.value.fingerprint))) {
      cancelApproval();
    }
  },
);

onBeforeUnmount(cancelApproval);

function onSubmit() {
  emit('connect', {
    serverUrl: serverUrl.value,
    deviceToken: deviceToken.value,
    keepAwake: keepAwake.value,
  });
}

function onKeepAwakeChange(event: Event) {
  const checked = (event.target as HTMLInputElement).checked;
  keepAwake.value = checked;
  if (props.status.enabled) {
    emit('toggleKeepAwake', checked);
  }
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
      class="remote-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="remote-dialog-title"
    >
      <div class="remote-header">
        <div>
          <span class="dialog-kicker">CONTROL REMOTO CIFRADO E2E</span>
          <h2 id="remote-dialog-title">Conectar con tu celular</h2>
        </div>
        <span class="status-pill" :class="`status-pill--${status.state}`">
          <i />
          {{
            status.state === 'connected'
              ? status.viewers > 0
                ? `Conectado (${status.viewers} viendo)`
                : 'Conectado'
              : status.state === 'connecting'
                ? 'Conectando…'
                : 'Desconectado'
          }}
        </span>
      </div>

      <p class="dialog-copy">
        Vincula esta computadora para monitorear y responder a tus agentes (Claude, Codex, Kiro,
        Muse, Antigravity) desde tu PWA móvil con cifrado de extremo a extremo.
      </p>

      <div v-if="status.fingerprint" class="fingerprint-box">
        <span class="fingerprint-label">Huella de este equipo</span>
        <code>{{ status.fingerprint }}</code>
      </div>
      <p v-if="status.fingerprint" class="fingerprint-help">
        El celular la muestra antes de conectar: confírmala solo si es idéntica. Así ni el servidor
        relay puede ver ni escribir en tus terminales.
      </p>

      <section v-if="status.pendingClients.length" class="clients clients--pending" role="alert">
        <h3>Celulares que piden acceso</h3>
        <p class="fingerprint-help">
          Aprueba solo si la huella coincide con la que muestra tu celular. Un celular aprobado
          puede ver y escribir en todas tus terminales.
        </p>
        <div v-if="approval" class="approval-confirm">
          <p class="fingerprint-help">
            Confirma que esta huella es idéntica a la que muestra tu celular:
          </p>
          <code>{{ approval.fingerprint }}</code>
          <div class="approval-actions">
            <button
              class="dialog-button dialog-button--quiet"
              type="button"
              @click="cancelApproval"
            >
              Cancelar
            </button>
            <button
              class="dialog-button dialog-button--primary"
              type="button"
              :disabled="busy || !approvalArmed"
              @click="onConfirmApproval"
            >
              Confirmar aprobación
            </button>
          </div>
        </div>
        <template v-else>
          <div v-for="fingerprint in status.pendingClients" :key="fingerprint" class="client-row">
            <code>{{ fingerprint }}</code>
            <button
              class="dialog-button dialog-button--quiet"
              type="button"
              :disabled="busy"
              @click="emit('authorize', fingerprint, false)"
            >
              Rechazar
            </button>
            <button
              class="dialog-button dialog-button--primary"
              type="button"
              :disabled="busy"
              @click="onApprove(fingerprint)"
            >
              Aprobar
            </button>
          </div>
        </template>
      </section>

      <section v-if="status.authorizedClients.length" class="clients">
        <h3>Celulares aprobados</h3>
        <div v-for="fingerprint in status.authorizedClients" :key="fingerprint" class="client-row">
          <code>{{ fingerprint }}</code>
          <button
            class="dialog-button dialog-button--danger"
            type="button"
            :disabled="busy"
            @click="emit('revoke', fingerprint)"
          >
            Quitar
          </button>
        </div>
      </section>

      <form class="remote-form" @submit.prevent="onSubmit">
        <label class="field">
          <span>URL del servidor relay</span>
          <input
            v-model="serverUrl"
            type="url"
            required
            placeholder="https://relay.ejemplo.com"
            autocomplete="off"
          />
        </label>

        <label class="field">
          <span>
            Token del dispositivo
            <small v-if="status.hasToken">(guardado — deja vacío para conservar el actual)</small>
          </span>
          <input
            v-model="deviceToken"
            type="password"
            :required="!status.hasToken"
            :placeholder="
              status.hasToken ? '••••••••••••••••••••••' : 'Pega el token generado en la PWA'
            "
            autocomplete="off"
          />
        </label>

        <label class="checkbox-row">
          <input :checked="keepAwake" type="checkbox" @change="onKeepAwakeChange" />
          <span>
            <strong>Evitar suspensión mientras esté conectado</strong>
            <small>Mantiene la sesión activa para que tus agentes no se pausen al alejarte.</small>
          </span>
        </label>

        <p v-if="error || status.lastError" class="remote-error" role="alert">
          {{ error || status.lastError }}
        </p>

        <div class="dialog-actions">
          <button class="dialog-button dialog-button--quiet" type="button" @click="emit('close')">
            Cerrar
          </button>
          <button
            v-if="status.enabled || status.state !== 'disconnected'"
            class="dialog-button dialog-button--danger"
            type="button"
            :disabled="busy"
            @click="emit('disconnect')"
          >
            Desconectar
          </button>
          <button class="dialog-button dialog-button--primary" type="submit" :disabled="busy">
            {{ status.state === 'connected' ? 'Guardar y reconectar' : 'Conectar' }}
          </button>
        </div>
      </form>
    </section>
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  z-index: 15;
  inset: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  place-items: center;
  padding: 20px;
  background: rgba(4, 9, 12, 0.72);
  backdrop-filter: blur(6px);
}

.remote-dialog {
  width: min(500px, 100%);
  padding: 24px;
  border: 1px solid var(--border-strong);
  border-radius: 16px;
  background: var(--header-bg);
  box-shadow: 0 24px 80px rgba(0, 0, 0, 0.45);
}

.remote-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
}

.dialog-kicker {
  color: var(--accent);
  font-size: 10px;
  font-weight: 800;
  letter-spacing: 0.14em;
}

.remote-dialog h2 {
  margin: 6px 0 0;
  font-size: 20px;
}

.dialog-copy {
  margin: 10px 0 0;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.5;
}

.status-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 4px 9px;
  border-radius: 999px;
  border: 1px solid var(--border-strong);
  font-size: 11px;
  font-weight: 700;
  white-space: nowrap;
}

.status-pill i {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--muted);
}

.status-pill--connected {
  border-color: rgba(0, 202, 145, 0.5);
  color: #00ca91;
  background: rgba(0, 202, 145, 0.12);
}

.status-pill--connected i {
  background: #00ca91;
}

.status-pill--connecting {
  border-color: rgba(245, 158, 11, 0.5);
  color: #fbbf24;
  background: rgba(245, 158, 11, 0.12);
}

.status-pill--connecting i {
  background: #fbbf24;
}

.fingerprint-box {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-top: 14px;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--pane-bg);
}

.fingerprint-label {
  color: var(--muted);
  font-size: 11px;
  font-weight: 600;
}

.fingerprint-box code {
  color: var(--accent);
  font-family: Menlo, monospace;
  font-size: 11px;
  font-weight: 700;
}

.fingerprint-help {
  margin: 6px 0 0;
  color: var(--muted);
  font-size: 11px;
  line-height: 1.45;
}

.clients {
  margin-top: 14px;
  padding: 10px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
}

.clients--pending {
  border-color: var(--warning);
}

.clients h3 {
  margin: 0;
  font-size: 12px;
}

.client-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
}

.client-row code {
  flex: 1;
  color: var(--text);
  font-family: Menlo, monospace;
  font-size: 11px;
  overflow-wrap: anywhere;
}

.approval-confirm code {
  display: block;
  margin-top: 8px;
  color: var(--accent);
  font-family: Menlo, monospace;
  font-size: 12px;
  font-weight: 700;
  overflow-wrap: anywhere;
}

.approval-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 10px;
}

.remote-form {
  display: flex;
  flex-direction: column;
  gap: 12px;
  margin-top: 16px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.field span {
  color: var(--text);
  font-size: 12px;
  font-weight: 600;
}

.field small {
  color: var(--muted);
  font-weight: 400;
}

.field input {
  padding: 9px 11px;
  border: 1px solid var(--border-strong);
  border-radius: 9px;
  color: var(--text);
  background: var(--pane-bg);
  font: inherit;
  font-size: 12px;
}

.field input:focus {
  outline: none;
  border-color: var(--accent);
}

.checkbox-row {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  padding: 9px 11px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--pane-bg);
  cursor: pointer;
}

.checkbox-row input {
  margin-top: 3px;
  accent-color: var(--accent);
}

.checkbox-row span {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.checkbox-row strong {
  color: var(--text);
  font-size: 12px;
}

.checkbox-row small {
  color: var(--muted);
  font-size: 11px;
}

.remote-error {
  margin: 0;
  padding: 8px 10px;
  border: 1px solid rgba(244, 63, 94, 0.4);
  border-radius: 8px;
  background: rgba(244, 63, 94, 0.12);
  color: #fda4af;
  font-size: 11px;
}

.dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 6px;
}

.dialog-button {
  padding: 8px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  color: var(--text);
  background: var(--pane-bg);
  cursor: pointer;
  font: inherit;
  font-size: 12px;
  font-weight: 700;
}

.dialog-button:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.dialog-button--quiet {
  color: var(--muted);
}

.dialog-button--danger {
  border-color: rgba(244, 63, 94, 0.45);
  color: #fda4af;
}

.dialog-button--primary {
  border-color: var(--accent);
  color: #031317;
  background: linear-gradient(135deg, var(--accent), var(--accent-alt));
}
</style>
