<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { TelegramStatus } from './telegram.ts';

const props = defineProps<{
  visible: boolean;
  status: TelegramStatus;
  busy: boolean;
  error?: string | undefined;
  testResult?: string | undefined;
}>();

const emit = defineEmits<{
  close: [];
  saveToken: [token: string];
  link: [];
  setEnabled: [enabled: boolean];
  setClaudeHook: [installed: boolean];
  setAntigravityHook: [installed: boolean];
  test: [];
  forget: [];
}>();

const token = ref('');

watch(
  () => props.visible,
  (visible) => {
    if (visible) token.value = '';
  },
);

const bot = computed(() => (props.status.bot ? `@${props.status.bot}` : 'tu bot'));

const pill = computed(() => {
  if (!props.status.configured) return { tone: 'off', text: 'Sin configurar' };
  if (!props.status.linked) return { tone: 'error', text: 'Sin vincular' };
  if (!props.status.enabled) return { tone: 'off', text: 'Apagado' };
  return { tone: 'on', text: `Activo · ${props.status.chatName ?? bot.value}` };
});

function onSaveToken() {
  const value = token.value.trim();
  if (value) emit('saveToken', value);
  token.value = '';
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
      class="telegram-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="telegram-dialog-title"
    >
      <div class="dialog-header">
        <div>
          <span class="dialog-kicker">AVISOS</span>
          <h2 id="telegram-dialog-title">Telegram al terminar un turno</h2>
        </div>
        <span class="status-pill" :class="`status-pill--${pill.tone}`">
          <i />
          {{ pill.text }}
        </span>
      </div>

      <p class="dialog-copy">
        Cuando un agente termina su turno y queda esperando tu respuesta, Zu Term te escribe desde
        tu propio bot. Funciona mientras Zu Term está abierto.
      </p>
      <p class="privacy-note">
        El mensaje solo dice qué agente terminó, el workspace y el nombre o la carpeta del split.
        Nunca comandos, salida ni el título de la conversación. Pasa por los servidores de Telegram
        sin cifrado de extremo a extremo.
      </p>

      <div class="telegram-form">
        <form class="step" @submit.prevent="onSaveToken">
          <span class="step-title">
            1. Token del bot
            <small v-if="status.configured" class="step-done">✓ {{ bot }}</small>
          </span>
          <p class="step-copy">
            Créalo con <code>@BotFather</code> (<code>/newbot</code>) y pega aquí el token. Se
            guarda solo en este equipo y no vuelve a mostrarse.
          </p>
          <div class="step-row field">
            <input
              v-model="token"
              type="password"
              autocomplete="off"
              spellcheck="false"
              :placeholder="status.configured ? '•••••••••• (guardado)' : '123456789:AA…'"
              aria-label="Token del bot"
            />
            <button class="dialog-button" type="submit" :disabled="busy || !token.trim()">
              Guardar
            </button>
          </div>
        </form>

        <div class="step">
          <span class="step-title">
            2. Tu chat
            <small v-if="status.linked" class="step-done"
              >✓ {{ status.chatName ?? 'vinculado' }}</small
            >
          </span>
          <div class="step-row">
            <p class="step-copy">
              Escríbele <code>/start</code> a {{ bot }} en Telegram y pulsa Vincular.
            </p>
            <button
              class="dialog-button"
              type="button"
              :disabled="busy || !status.configured"
              @click="emit('link')"
            >
              {{ status.linked ? 'Volver a vincular' : 'Vincular' }}
            </button>
          </div>
        </div>

        <div class="step">
          <span class="step-title">3. Hooks de agentes</span>
          <p class="step-copy">
            Añade un hook <code>Stop</code> que avisa a Zu Term al terminar cada turno; fuera de Zu
            Term no hace nada. Las sesiones ya abiertas lo toman al reiniciarse.
          </p>
          <div class="hook-list">
            <div class="hook-row">
              <div class="hook-meta">
                <span class="hook-name">
                  Claude Code
                  <small v-if="status.claudeHook" class="step-done">✓ activo</small>
                </span>
                <code>~/.claude/settings.json</code>
              </div>
              <button
                class="dialog-button"
                :class="status.claudeHook ? 'dialog-button--danger' : ''"
                type="button"
                :disabled="busy"
                @click="emit('setClaudeHook', !status.claudeHook)"
              >
                {{ status.claudeHook ? 'Quitar' : 'Activar' }}
              </button>
            </div>
            <div class="hook-row">
              <div class="hook-meta">
                <span class="hook-name">
                  Antigravity (<code>agy</code>)
                  <small v-if="status.antigravityHook" class="step-done">✓ activo</small>
                </span>
                <code>~/.gemini/config/hooks.json</code>
              </div>
              <button
                class="dialog-button"
                :class="status.antigravityHook ? 'dialog-button--danger' : ''"
                type="button"
                :disabled="busy"
                @click="emit('setAntigravityHook', !status.antigravityHook)"
              >
                {{ status.antigravityHook ? 'Quitar' : 'Activar' }}
              </button>
            </div>
          </div>
        </div>

        <p v-if="error || status.loadError" class="dialog-error" role="alert">
          {{ error || status.loadError }}
        </p>
        <p v-if="testResult" class="dialog-ok" role="status">{{ testResult }}</p>

        <div class="dialog-actions">
          <button
            v-if="status.configured"
            class="dialog-button dialog-button--quiet"
            type="button"
            :disabled="busy"
            title="Borra el token y el chat guardados"
            @click="emit('forget')"
          >
            Olvidar bot
          </button>
          <button class="dialog-button dialog-button--quiet" type="button" @click="emit('close')">
            Cerrar
          </button>
          <button
            class="dialog-button"
            type="button"
            :disabled="busy || !status.linked"
            @click="emit('test')"
          >
            Probar
          </button>
          <button
            v-if="status.linked"
            class="dialog-button"
            :class="status.enabled ? 'dialog-button--danger' : 'dialog-button--primary'"
            type="button"
            :disabled="busy"
            @click="emit('setEnabled', !status.enabled)"
          >
            {{ status.enabled ? 'Apagar' : 'Encender' }}
          </button>
        </div>
      </div>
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

.telegram-dialog {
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

.telegram-dialog h2 {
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

.telegram-form {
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

.step {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 11px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--pane-bg);
}

.step-title {
  color: var(--text);
  font-size: 12px;
  font-weight: 700;
}

.step-copy {
  margin: 0;
  color: var(--muted);
  font-size: 11px;
  line-height: 1.5;
}

.step-row {
  display: flex;
  flex-direction: row;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.step-row input {
  flex: 1;
  min-width: 0;
}

.step-row button {
  flex-shrink: 0;
}

.step-done {
  color: #00ca91;
}

.hook-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.hook-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 8px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--header-bg);
}

.hook-row button {
  flex-shrink: 0;
}

.hook-meta {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.hook-meta code {
  color: var(--muted);
  font-size: 10px;
}

.hook-name {
  color: var(--text);
  font-size: 12px;
  font-weight: 600;
}
</style>
