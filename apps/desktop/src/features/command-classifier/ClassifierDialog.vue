<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  PRESETS,
  applyPreset,
  formFromStatus,
  inputFromForm,
  presetById,
  type ClassifierForm,
  type ClassifierInput,
  type ClassifierStatus,
  type PresetId,
} from './classifier.ts';

const props = defineProps<{
  visible: boolean;
  status: ClassifierStatus;
  busy: boolean;
  error?: string | undefined;
  testResult?: string | undefined;
}>();

const emit = defineEmits<{
  close: [];
  save: [input: ClassifierInput];
  setEnabled: [enabled: boolean];
  test: [];
}>();

const form = ref<ClassifierForm>(formFromStatus(props.status));

watch(
  () => props.visible,
  (visible) => {
    if (visible) form.value = formFromStatus(props.status);
  },
);

watch(
  () => props.status.enabled,
  (enabled) => {
    form.value.enabled = enabled;
  },
);

const preset = computed(() => presetById(form.value.presetId));
const workersAi = computed(() => preset.value.provider === 'workers-ai');

const pill = computed(() => {
  if (!props.status.configured) return { tone: 'off', text: 'Sin configurar' };
  if (!props.status.enabled) return { tone: 'off', text: 'Apagado' };
  if (props.status.lastError || !props.status.active) return { tone: 'error', text: 'Con errores' };
  return { tone: 'on', text: `Activo · ${props.status.label}` };
});

function onPreset(event: Event) {
  form.value = applyPreset(form.value, (event.target as HTMLSelectElement).value as PresetId);
}

function onSubmit() {
  emit('save', inputFromForm(form.value));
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
      class="classifier-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="classifier-dialog-title"
    >
      <div class="dialog-header">
        <div>
          <span class="dialog-kicker">VIGILANTE DE COMANDOS</span>
          <h2 id="classifier-dialog-title">Modelo de segunda opinión</h2>
        </div>
        <span class="status-pill" :class="`status-pill--${pill.tone}`">
          <i />
          {{ pill.text }}
        </span>
      </div>

      <p class="dialog-copy">
        Las reglas se aplican siempre. Con el modelo activo, cada comando que las reglas no marcan
        como crítico se consulta además a un modelo de decisión (API SystemOne), que solo puede
        subir su riesgo.
      </p>
      <p class="privacy-note">
        Se envía el comando ya censurado, la carpeta (con tu home como <code>~</code>), el agente y
        el origen. Nunca la salida de los comandos.
      </p>

      <form class="classifier-form" @submit.prevent="onSubmit">
        <label class="checkbox-row">
          <input v-model="form.enabled" type="checkbox" />
          <span>
            <strong>Usar el modelo para evaluar comandos</strong>
            <small>Apagado, se conserva la configuración y solo aplican las reglas.</small>
          </span>
        </label>

        <label class="field">
          <span>Proveedor</span>
          <select :value="form.presetId" @change="onPreset">
            <option v-for="option in PRESETS" :key="option.id" :value="option.id">
              {{ option.label }}
            </option>
          </select>
          <small>{{ preset.hint }}</small>
        </label>

        <template v-if="workersAi">
          <label class="field">
            <span>Account ID de Cloudflare</span>
            <input
              v-model="form.accountId"
              required
              autocomplete="off"
              spellcheck="false"
              placeholder="32 caracteres hexadecimales"
            />
          </label>
          <label class="field">
            <span>Modelo</span>
            <select v-model="form.model">
              <option value="clef">clef (27B, más preciso)</option>
              <option value="clef-flash">clef-flash (9B, más rápido y barato)</option>
            </select>
          </label>
        </template>
        <template v-else>
          <label class="field">
            <span>URL del endpoint</span>
            <input
              v-model="form.url"
              type="url"
              required
              autocomplete="off"
              spellcheck="false"
              placeholder="https://…/v1/systemone"
            />
          </label>
          <label class="field">
            <span>Modelo</span>
            <input v-model="form.model" required autocomplete="off" spellcheck="false" />
          </label>
        </template>

        <label class="field">
          <span>
            Token o API key
            <small v-if="status.hasToken">(guardado — deja vacío para conservar el actual)</small>
          </span>
          <input
            v-model="form.token"
            type="password"
            :required="workersAi && !status.hasToken"
            :placeholder="
              status.hasToken
                ? '••••••••••••••••••••••'
                : workersAi
                  ? 'Token con permiso Workers AI'
                  : 'Opcional'
            "
            autocomplete="off"
          />
          <small v-if="status.hasToken"
            >Si cambias de proveedor o de URL, el token guardado no se reutiliza.</small
          >
        </label>

        <label class="field">
          <span>Consultas máximas por día</span>
          <input v-model.number="form.dailyLimit" type="number" min="1" max="100000" required />
          <small>Los comandos repetidos se responden de caché y no cuentan.</small>
        </label>

        <p v-if="error || status.lastError" class="dialog-error" role="alert">
          {{ error || status.lastError }}
        </p>
        <p v-if="testResult" class="dialog-ok" role="status">{{ testResult }}</p>

        <div class="dialog-actions">
          <button class="dialog-button dialog-button--quiet" type="button" @click="emit('close')">
            Cerrar
          </button>
          <button
            class="dialog-button"
            type="button"
            :disabled="busy || !status.configured"
            title="Envía «rm -rf ~/» con la configuración guardada"
            @click="emit('test')"
          >
            Probar
          </button>
          <button
            v-if="status.configured"
            class="dialog-button"
            :class="status.enabled ? 'dialog-button--danger' : ''"
            type="button"
            :disabled="busy"
            @click="emit('setEnabled', !status.enabled)"
          >
            {{ status.enabled ? 'Apagar' : 'Encender' }}
          </button>
          <button class="dialog-button dialog-button--primary" type="submit" :disabled="busy">
            Guardar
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

.classifier-dialog {
  width: min(520px, 100%);
  max-height: calc(100vh - 40px);
  overflow-y: auto;
  padding: 24px;
  border: 1px solid var(--border-strong);
  border-radius: 16px;
  background: var(--header-bg);
  box-shadow: 0 24px 80px rgba(0, 0, 0, 0.45);
}

.dialog-header {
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

.classifier-dialog h2 {
  margin: 6px 0 0;
  font-size: 20px;
}

.dialog-copy,
.privacy-note {
  margin: 10px 0 0;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.5;
}

.privacy-note {
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--pane-bg);
  font-size: 11px;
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

.status-pill--on {
  border-color: rgba(0, 202, 145, 0.5);
  color: #00ca91;
  background: rgba(0, 202, 145, 0.12);
}

.status-pill--on i {
  background: #00ca91;
}

.status-pill--error {
  border-color: rgba(245, 158, 11, 0.5);
  color: #fbbf24;
  background: rgba(245, 158, 11, 0.12);
}

.status-pill--error i {
  background: #fbbf24;
}

.classifier-form {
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
  font-size: 11px;
  font-weight: 400;
}

.field input,
.field select {
  padding: 9px 11px;
  border: 1px solid var(--border-strong);
  border-radius: 9px;
  color: var(--text);
  background: var(--pane-bg);
  font: inherit;
  font-size: 12px;
}

.field input:focus,
.field select:focus {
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

.dialog-error,
.dialog-ok {
  margin: 0;
  padding: 8px 10px;
  border-radius: 8px;
  font-size: 11px;
}

.dialog-error {
  border: 1px solid rgba(244, 63, 94, 0.4);
  background: rgba(244, 63, 94, 0.12);
  color: #fda4af;
}

.dialog-ok {
  border: 1px solid rgba(0, 202, 145, 0.4);
  background: rgba(0, 202, 145, 0.12);
  color: #6ee7b7;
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
