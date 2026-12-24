<script setup lang="ts">
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import { computed, defineAsyncComponent, ref, useTemplateRef } from 'vue';
import { linkClient } from '../links/link-client.ts';
import { shortPath } from '../pane-header/pane-title.ts';
import {
  detectLineEnding,
  editorLanguageFromFileName,
  editorLanguageLabel,
  formatCursorStatus,
  type EditorCursorInfo,
  type EditorTargetLocation,
} from './editor-meta.ts';
import type { FileContent } from './files-client.ts';
import { resolveMarkdownHref } from './markdown.ts';
import MarkdownView from './MarkdownView.vue';
import {
  formatFileSize,
  isMarkdownFile,
  languageFromFileName,
  tokenizeCodeLine,
} from './syntax.ts';

const CodeEditor = defineAsyncComponent(() => import('./CodeEditor.vue'));

const props = defineProps<{
  file: FileContent | null;
  loading: boolean;
  error: string;
  markdownRaw: boolean;
  wrapLines: boolean;
  canEdit: boolean;
  editing: boolean;
  draft: string;
  targetLocation?: EditorTargetLocation | null | undefined;
  dirty: boolean;
  saving: boolean;
  saveError: string;
  saveConflict: boolean;
  savedAt: number | null;
  home?: string | undefined;
}>();

const emit = defineEmits<{
  toggleMarkdownRaw: [];
  toggleWrapLines: [];
  openFile: [path: string];
  startEdit: [];
  cancelEdit: [];
  save: [];
  forceSave: [];
  reloadFile: [];
  'update:draft': [value: string];
}>();

interface CodeEditorHandle {
  focus: () => void;
  openSearch: () => void;
  openGotoLine: () => void;
}

const copied = ref(false);
const editorRef = useTemplateRef<CodeEditorHandle>('editorRef');
const cursorInfo = ref<EditorCursorInfo>({ line: 1, col: 1, selectedChars: 0, selections: 1 });

const isMarkdown = computed(() => Boolean(props.file && isMarkdownFile(props.file.name)));
const showFormattedMarkdown = computed(
  () => !props.editing && isMarkdown.value && !props.markdownRaw && !props.file?.binary,
);
const language = computed(() => (props.file ? languageFromFileName(props.file.name) : 'plain'));
const editorLanguage = computed(() =>
  props.file ? editorLanguageFromFileName(props.file.name) : 'plain',
);
const cursorLabel = computed(() => formatCursorStatus(cursorInfo.value));
const lineEnding = computed(() => detectLineEnding(props.draft));
const lines = computed(() => {
  if (!props.file || props.file.binary) return [];
  return props.file.content.replace(/\r\n?/g, '\n').split('\n');
});
const activeLineCount = computed(() => {
  if (props.editing) {
    return props.draft.replace(/\r\n?/g, '\n').split('\n').length;
  }
  return lines.value.length;
});
const activeByteSize = computed(() => {
  if (!props.file) return 0;
  if (props.editing) {
    return new TextEncoder().encode(props.draft).length;
  }
  return props.file.size;
});
const displayPath = computed(() => (props.file ? shortPath(props.file.path, props.home, 90) : ''));

async function copyText(text: string) {
  try {
    await writeText(text);
  } catch {
    await navigator.clipboard?.writeText(text).catch(() => {});
  }
}

async function copyAll() {
  if (!props.file || props.file.binary) return;
  await copyText(props.editing ? props.draft : props.file.content);
  copied.value = true;
  window.setTimeout(() => {
    copied.value = false;
  }, 1600);
}

function openExternal() {
  if (!props.file) return;
  void linkClient.open(props.file.path, undefined).catch(() => {});
}

function onMarkdownHref(href: string) {
  if (!props.file) return;
  const resolved = resolveMarkdownHref(href, props.file.path);
  if (!resolved) return;
  if (resolved.kind === 'external') {
    void linkClient.open(resolved.url, undefined).catch(() => {});
  } else {
    emit('openFile', resolved.path);
  }
}

function onSaveShortcut() {
  if (props.dirty && !props.saving) {
    emit('save');
  }
}

function onEditorShellEsc(event: KeyboardEvent) {
  if (event.defaultPrevented) {
    event.stopPropagation();
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  emit('cancelEdit');
}
</script>

<template>
  <section class="viewer">
    <div v-if="loading" class="viewer-state">Cargando archivo…</div>
    <div v-else-if="error" class="viewer-state viewer-state--error" role="alert">{{ error }}</div>
    <div v-else-if="!file" class="viewer-state">
      Selecciona un archivo en el navegador o abre <code>.handoff.md</code>.
    </div>
    <template v-else>
      <header class="viewer-bar">
        <div class="viewer-meta">
          <strong class="viewer-name">{{ file.name }}</strong>
          <span v-if="dirty" class="viewer-pill viewer-pill--dirty">• Sin guardar</span>
          <span v-else-if="editing && savedAt" class="viewer-pill viewer-pill--saved">
            ✓ Guardado
          </span>
          <span class="viewer-path" :title="file.path">{{ displayPath }}</span>
        </div>
        <span class="viewer-stats">
          {{ formatFileSize(activeByteSize) }}
          <template v-if="!file.binary"> · {{ activeLineCount }} líneas</template>
        </span>
        <div class="viewer-controls">
          <template v-if="editing">
            <button
              class="viewer-btn"
              type="button"
              title="Buscar y reemplazar (Cmd/Ctrl+F)"
              @click="editorRef?.openSearch()"
            >
              Buscar
            </button>
            <button
              class="viewer-btn"
              :class="{ active: wrapLines }"
              type="button"
              @click="emit('toggleWrapLines')"
            >
              Ajustar
            </button>
            <button
              class="viewer-btn viewer-btn--primary"
              type="button"
              :disabled="!dirty || saving"
              title="Guardar cambios (Cmd/Ctrl+S)"
              @click="emit('save')"
            >
              {{ saving ? 'Guardando…' : 'Guardar' }}
            </button>
            <button
              class="viewer-btn"
              type="button"
              :disabled="saving"
              title="Salir del editor (Esc)"
              @click="emit('cancelEdit')"
            >
              {{ dirty ? 'Cancelar' : 'Salir' }}
            </button>
          </template>
          <template v-else>
            <button
              v-if="canEdit"
              class="viewer-btn viewer-btn--edit"
              type="button"
              title="Editar archivo de texto"
              @click="emit('startEdit')"
            >
              ✎ Editar
            </button>
            <button
              v-if="isMarkdown && !file.binary"
              class="viewer-btn"
              :class="{ active: !markdownRaw }"
              type="button"
              @click="emit('toggleMarkdownRaw')"
            >
              {{ markdownRaw ? 'Vista previa' : 'Ver código' }}
            </button>
            <button
              v-if="!showFormattedMarkdown && !file.binary"
              class="viewer-btn"
              :class="{ active: wrapLines }"
              type="button"
              @click="emit('toggleWrapLines')"
            >
              Ajustar
            </button>
            <button v-if="!file.binary" class="viewer-btn" type="button" @click="copyAll">
              {{ copied ? 'Copiado' : 'Copiar' }}
            </button>
            <button
              class="viewer-btn"
              type="button"
              title="Abrir con app del sistema"
              @click="openExternal"
            >
              Abrir ↗
            </button>
          </template>
        </div>
      </header>

      <div v-if="saveConflict" class="viewer-notice viewer-notice--conflict" role="alert">
        <span>{{ saveError }}</span>
        <div class="viewer-notice-actions">
          <button class="viewer-btn" type="button" :disabled="saving" @click="emit('reloadFile')">
            Recargar del disco
          </button>
          <button
            class="viewer-btn viewer-btn--danger"
            type="button"
            :disabled="saving"
            @click="emit('forceSave')"
          >
            Sobrescribir
          </button>
        </div>
      </div>
      <p v-else-if="saveError" class="viewer-notice viewer-notice--error" role="alert">
        {{ saveError }}
      </p>

      <p v-if="file.truncated" class="viewer-notice">
        Archivo muy grande: se muestran solo los primeros 1 MB (solo lectura).
      </p>

      <div v-if="file.binary" class="viewer-state">
        <p>Archivo binario ({{ formatFileSize(file.size) }}) — no se puede mostrar como texto.</p>
        <button class="viewer-btn active" type="button" @click="openExternal">
          Abrir / Mostrar en el sistema
        </button>
      </div>

      <div v-else-if="editing" class="viewer-editor-shell" @keydown.esc="onEditorShellEsc">
        <CodeEditor
          ref="editorRef"
          class="viewer-editor"
          :model-value="draft"
          :file-name="file.name"
          :wrap-lines="wrapLines"
          :target-location="targetLocation"
          @update:model-value="emit('update:draft', $event)"
          @save="onSaveShortcut"
          @cursor-change="cursorInfo = $event"
        />
        <footer class="viewer-editor-footer">
          <span class="footer-status">{{ cursorLabel }}</span>
          <span class="footer-status">{{ editorLanguageLabel(editorLanguage) }}</span>
          <span class="footer-status">{{ lineEnding }}</span>
          <span class="footer-status">2 espacios</span>
          <span class="footer-hints">
            Cmd/Ctrl+S guardar · Cmd/Ctrl+F buscar · Cmd/Ctrl+D multi-cursor · Alt+G ir a línea ·
            Cmd/Ctrl+/ comentar · Esc salir
          </span>
        </footer>
      </div>

      <div v-else-if="showFormattedMarkdown" class="viewer-scroll">
        <MarkdownView
          :source="file.content"
          @open-href="onMarkdownHref"
          @copy-code="(code) => void copyText(code)"
        />
      </div>

      <div v-else class="viewer-scroll viewer-code" :class="{ wrap: wrapLines }">
        <div v-for="(line, idx) in lines" :key="idx" class="code-row">
          <span class="code-ln">{{ idx + 1 }}</span>
          <span class="code-text"
            ><span
              v-for="(tok, tIdx) in tokenizeCodeLine(line, language)"
              :key="tIdx"
              :class="tok.kind !== 'plain' ? `tok-${tok.kind}` : undefined"
              >{{ tok.text }}</span
            >{{ line.length === 0 ? ' ' : '' }}</span
          >
        </div>
      </div>
    </template>
  </section>
</template>

<style scoped>
.viewer {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  background: var(--bg);
}

.viewer-bar {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 14px;
  border-bottom: 1px solid var(--border);
  background: var(--header-bg);
}

.viewer-meta {
  display: flex;
  align-items: baseline;
  gap: 8px;
  flex: 1;
  min-width: 0;
}

.viewer-name {
  color: var(--text);
  font-size: 12.5px;
  font-weight: 750;
  white-space: nowrap;
}

.viewer-path {
  color: var(--muted);
  font-family: Menlo, monospace;
  font-size: 11px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.viewer-stats {
  color: var(--muted);
  font-family: Menlo, monospace;
  font-size: 11px;
  white-space: nowrap;
}

.viewer-controls {
  display: flex;
  align-items: center;
  gap: 6px;
}

.viewer-btn {
  padding: 4px 8px;
  border: 1px solid var(--border-strong);
  border-radius: 7px;
  background: var(--pane-bg);
  color: var(--muted);
  cursor: pointer;
  font: inherit;
  font-size: 11px;
  font-weight: 700;
  white-space: nowrap;
}

.viewer-btn:hover:not(:disabled) {
  border-color: var(--accent);
  color: var(--text);
}

.viewer-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.viewer-btn.active {
  border-color: var(--accent-border);
  background: var(--accent-soft);
  color: var(--accent);
}

.viewer-btn--edit {
  border-color: var(--accent-border);
  color: var(--text);
}

.viewer-btn--primary {
  border-color: rgba(0, 202, 145, 0.55);
  background: rgba(0, 202, 145, 0.16);
  color: #00ca91;
}

.viewer-btn--primary:hover:not(:disabled) {
  border-color: #00ca91;
  background: rgba(0, 202, 145, 0.25);
  color: #34f5bc;
}

.viewer-btn--danger {
  border-color: rgba(244, 63, 94, 0.55);
  background: rgba(244, 63, 94, 0.16);
  color: #fda4af;
}

.viewer-btn--danger:hover:not(:disabled) {
  border-color: #fb7185;
  background: rgba(244, 63, 94, 0.28);
  color: #fecdd3;
}

.viewer-pill {
  padding: 1px 7px;
  border-radius: 999px;
  font-size: 10.5px;
  font-weight: 700;
  white-space: nowrap;
}

.viewer-pill--dirty {
  background: rgba(245, 158, 11, 0.16);
  color: #fbbf24;
}

.viewer-pill--saved {
  background: rgba(0, 202, 145, 0.14);
  color: #00ca91;
}

.viewer-notice {
  margin: 0;
  padding: 6px 14px;
  border-bottom: 1px solid rgba(245, 158, 11, 0.35);
  background: rgba(245, 158, 11, 0.1);
  color: #fbbf24;
  font-size: 11.5px;
}

.viewer-notice--error {
  border-bottom-color: rgba(244, 63, 94, 0.4);
  background: rgba(244, 63, 94, 0.12);
  color: #fda4af;
}

.viewer-notice--conflict {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  border-bottom-color: rgba(245, 158, 11, 0.45);
  background: rgba(245, 158, 11, 0.14);
  color: #fbbf24;
}

.viewer-notice-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.viewer-editor-shell {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
}

.viewer-editor {
  display: flex;
  flex: 1;
  flex-direction: column;
  width: 100%;
  min-height: 0;
}

.viewer-editor-footer {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 5px 14px;
  border-top: 1px solid var(--border);
  background: var(--header-bg);
  color: var(--muted);
  font-size: 10.5px;
  overflow: hidden;
}

.footer-status {
  color: var(--text);
  font-family: Menlo, 'JetBrains Mono', monospace;
  font-size: 10.5px;
  white-space: nowrap;
}

.footer-hints {
  margin-left: auto;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.viewer-state {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding: 24px;
  color: var(--muted);
  font-size: 13px;
  text-align: center;
}

.viewer-state--error {
  color: #fda4af;
}

.viewer-scroll {
  flex: 1;
  min-height: 0;
  overflow: auto;
}

.viewer-code {
  padding: 10px 0 24px;
  font-family: Menlo, monospace;
  font-size: 12px;
  line-height: 1.5;
  user-select: text;
}

.code-row {
  display: flex;
  padding: 0 14px 0 0;
}

.code-row:hover {
  background: rgba(255, 255, 255, 0.025);
}

.code-ln {
  flex: 0 0 48px;
  padding-right: 12px;
  color: var(--muted);
  opacity: 0.55;
  text-align: right;
  user-select: none;
}

.code-text {
  flex: 1;
  min-width: 0;
  white-space: pre;
}

.viewer-code.wrap .code-text {
  white-space: pre-wrap;
  word-break: break-word;
}

.tok-comment {
  color: #6b7d93;
  font-style: italic;
}

.tok-string {
  color: #7ee787;
}

.tok-keyword {
  color: #79c0ff;
  font-weight: 600;
}

.tok-number {
  color: #f2cc60;
}

.tok-property {
  color: #56d4dd;
}
</style>
