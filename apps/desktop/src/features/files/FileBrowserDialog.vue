<script setup lang="ts">
import { ask, open as openDialog } from '@tauri-apps/plugin-dialog';
import { computed, nextTick, useTemplateRef, watch } from 'vue';
import { linkClient } from '../links/link-client.ts';
import FileViewer from './FileViewer.vue';
import { buildBreadcrumbs, type FilesView, type TreeRow } from './files-view.ts';
import { formatFileSize, isMarkdownFile } from './syntax.ts';

const props = defineProps<{
  view: FilesView['state'];
  rows: TreeRow[];
  canEdit: boolean;
  dirty: boolean;
  home?: string | undefined;
}>();

const emit = defineEmits<{
  close: [];
  refresh: [];
  navigate: [dirPath: string];
  goUp: [];
  toggleFolder: [dirPath: string];
  selectFile: [filePath: string];
  toggleHidden: [];
  toggleSidebar: [];
  toggleMarkdownRaw: [];
  toggleWrapLines: [];
  openHandoff: [];
  startEdit: [];
  cancelEdit: [];
  saveFile: [];
  forceSaveFile: [];
  reloadFile: [];
  openFolderWindow: [dirPath: string];
  'update:draft': [value: string];
  'update:filter': [value: string];
}>();

const dialog = useTemplateRef<HTMLElement>('dialog');
const crumbs = computed(() => buildBreadcrumbs(props.view.currentDir, props.home));
const viewingHandoff = computed(() =>
  Boolean(props.view.handoffPath && props.view.selectedFile === props.view.handoffPath),
);

watch(
  () => props.view.open,
  async (open) => {
    if (!open) return;
    await nextTick();
    dialog.value?.focus();
  },
);

async function confirmDiscardChanges(): Promise<boolean> {
  if (!props.dirty) return true;
  try {
    return await ask('Tienes cambios sin guardar en el archivo actual. ¿Descartarlos?', {
      title: 'Cambios sin guardar',
      kind: 'warning',
      okLabel: 'Descartar',
      cancelLabel: 'Seguir editando',
    });
  } catch {
    return window.confirm('Tienes cambios sin guardar en el archivo actual. ¿Descartarlos?');
  }
}

async function requestClose() {
  if (!(await confirmDiscardChanges())) return;
  emit('close');
}

async function requestRefresh() {
  if (!(await confirmDiscardChanges())) return;
  emit('refresh');
}

async function requestSelectFile(filePath: string) {
  if (filePath === props.view.selectedFile && props.view.editing) return;
  if (!(await confirmDiscardChanges())) return;
  emit('selectFile', filePath);
}

async function requestOpenHandoff() {
  if (!(await confirmDiscardChanges())) return;
  emit('openHandoff');
}

async function requestCancelEdit() {
  if (!(await confirmDiscardChanges())) return;
  emit('cancelEdit');
}

async function openFolderPicker() {
  try {
    const defaultPath = props.view.currentDir || props.home;
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title: 'Abrir carpeta',
      ...(defaultPath ? { defaultPath } : {}),
    });
    const picked = Array.isArray(selected) ? selected[0] : selected;
    if (typeof picked === 'string' && picked.trim().length > 0) {
      emit('navigate', picked);
    }
  } catch {
    // Cancelado o fuera del entorno Tauri.
  }
}

function openInSystem(dirPath: string) {
  if (!dirPath) return;
  void linkClient.open(dirPath, undefined).catch(() => {});
}

function onEntryClick(row: TreeRow) {
  if (row.entry.kind === 'dir') {
    emit('toggleFolder', row.entry.path);
  } else {
    void requestSelectFile(row.entry.path);
  }
}

function onEntryDblClick(row: TreeRow) {
  if (row.entry.kind === 'dir') {
    emit('navigate', row.entry.path);
  }
}
</script>

<template>
  <div
    v-if="view.open"
    class="modal-backdrop"
    role="presentation"
    @click.self="void requestClose()"
    @keydown.esc.stop="void requestClose()"
  >
    <section
      ref="dialog"
      class="files-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="files-dialog-title"
      tabindex="-1"
    >
      <header class="files-header">
        <button
          class="header-pill"
          :class="{ active: view.sidebarVisible }"
          type="button"
          title="Mostrar u ocultar navegador de carpetas"
          @click="emit('toggleSidebar')"
        >
          ☰ Carpetas
        </button>

        <button
          class="icon-btn"
          type="button"
          :disabled="!view.parentDir || view.dirLoading"
          title="Subir a la carpeta padre"
          aria-label="Subir a la carpeta padre"
          @click="emit('goUp')"
        >
          ↑
        </button>

        <nav id="files-dialog-title" class="breadcrumbs" aria-label="Ruta actual">
          <template v-for="(crumb, idx) in crumbs" :key="crumb.path">
            <span v-if="idx > 0" class="crumb-sep" aria-hidden="true">/</span>
            <button
              class="crumb-btn"
              :class="{ current: idx === crumbs.length - 1 }"
              type="button"
              :title="crumb.path"
              @click="emit('navigate', crumb.path)"
            >
              {{ crumb.label }}
            </button>
          </template>
        </nav>

        <button
          class="header-pill"
          type="button"
          title="Elegir otra carpeta para explorar"
          @click="void openFolderPicker()"
        >
          Abrir carpeta…
        </button>

        <button
          class="header-pill"
          type="button"
          :disabled="!view.currentDir"
          title="Abrir la carpeta actual en una nueva ventana de Zu Term"
          @click="emit('openFolderWindow', view.currentDir)"
        >
          ⊞ Ventana
        </button>

        <button
          class="header-pill"
          type="button"
          :disabled="!view.currentDir"
          title="Abrir la carpeta actual en el explorador del sistema"
          @click="openInSystem(view.currentDir)"
        >
          Carpeta ↗
        </button>

        <button
          v-if="view.handoffPath"
          class="header-pill handoff-pill"
          :class="{ active: viewingHandoff }"
          type="button"
          :title="`Abrir ${view.handoffPath}`"
          @click="void requestOpenHandoff()"
        >
          ✦ Handoff
        </button>

        <button
          class="header-pill"
          :class="{ active: view.showHidden }"
          type="button"
          title="Mostrar u ocultar archivos ocultos (dotfiles)"
          @click="emit('toggleHidden')"
        >
          Ocultos
        </button>

        <button
          class="icon-btn"
          type="button"
          :disabled="view.dirLoading || view.fileLoading || view.saving"
          title="Actualizar"
          aria-label="Actualizar"
          @click="void requestRefresh()"
        >
          ↻
        </button>
        <button
          class="icon-btn"
          type="button"
          title="Cerrar (Esc)"
          aria-label="Cerrar"
          @click="void requestClose()"
        >
          ×
        </button>
      </header>

      <div class="files-body">
        <aside v-if="view.sidebarVisible" class="files-sidebar" aria-label="Navegador de carpetas">
          <div class="filter-box">
            <input
              :value="view.filter"
              type="search"
              placeholder="Filtrar archivos…"
              aria-label="Filtrar archivos"
              @input="emit('update:filter', ($event.target as HTMLInputElement).value)"
            />
          </div>

          <div v-if="view.dirLoading && rows.length === 0" class="sidebar-state">Cargando…</div>
          <div v-else-if="view.dirError" class="sidebar-state sidebar-state--error" role="alert">
            {{ view.dirError }}
          </div>
          <div v-else-if="rows.length === 0" class="sidebar-state">Carpeta vacía</div>

          <ul v-else class="tree-list">
            <li v-for="row in rows" :key="row.entry.path">
              <div
                class="tree-row"
                :class="{
                  selected: view.selectedFile === row.entry.path,
                  hidden: row.entry.hidden,
                }"
                :style="{ paddingLeft: `${8 + row.depth * 14}px` }"
                :title="row.entry.path"
                @click="onEntryClick(row)"
                @dblclick="onEntryDblClick(row)"
              >
                <span class="tree-glyph" aria-hidden="true">
                  <template v-if="row.entry.kind === 'dir'">
                    {{ row.loading ? '…' : row.expanded ? '▾' : '▸' }}
                  </template>
                  <template v-else-if="isMarkdownFile(row.entry.name)">◆</template>
                  <template v-else>·</template>
                </span>
                <span class="tree-name" :class="{ 'is-dir': row.entry.kind === 'dir' }">
                  {{ row.entry.name }}{{ row.entry.kind === 'dir' ? '/' : '' }}
                </span>
                <span v-if="row.entry.isSymlink" class="tree-meta">↪</span>
                <span v-else-if="row.entry.kind === 'file'" class="tree-meta">
                  {{ formatFileSize(row.entry.size) }}
                </span>
                <span v-if="row.entry.kind === 'dir'" class="tree-actions">
                  <button
                    class="tree-action"
                    type="button"
                    title="Abrir carpeta en el explorador del sistema"
                    aria-label="Abrir carpeta en el explorador del sistema"
                    @click.stop="openInSystem(row.entry.path)"
                  >
                    ↗
                  </button>
                  <button
                    class="tree-action"
                    type="button"
                    title="Abrir carpeta en nueva ventana de Zu Term"
                    aria-label="Abrir carpeta en nueva ventana de Zu Term"
                    @click.stop="emit('openFolderWindow', row.entry.path)"
                  >
                    ⊞
                  </button>
                  <button
                    class="tree-action"
                    type="button"
                    title="Entrar en esta carpeta"
                    aria-label="Entrar en esta carpeta"
                    @click.stop="emit('navigate', row.entry.path)"
                  >
                    →
                  </button>
                </span>
              </div>
            </li>
          </ul>

          <p v-if="view.truncated" class="sidebar-truncated">
            Se muestran los primeros 1000 elementos.
          </p>
        </aside>

        <FileViewer
          :file="view.fileContent"
          :loading="view.fileLoading"
          :error="view.fileError"
          :markdown-raw="view.markdownRaw"
          :wrap-lines="view.wrapLines"
          :can-edit="canEdit"
          :editing="view.editing"
          :draft="view.draft"
          :target-location="view.targetLocation"
          :dirty="dirty"
          :saving="view.saving"
          :save-error="view.saveError"
          :save-conflict="view.saveConflict"
          :saved-at="view.savedAt"
          :home="home"
          @toggle-markdown-raw="emit('toggleMarkdownRaw')"
          @toggle-wrap-lines="emit('toggleWrapLines')"
          @open-file="(path) => void requestSelectFile(path)"
          @start-edit="emit('startEdit')"
          @cancel-edit="void requestCancelEdit()"
          @save="emit('saveFile')"
          @force-save="emit('forceSaveFile')"
          @reload-file="emit('reloadFile')"
          @update:draft="(value) => emit('update:draft', value)"
        />
      </div>
    </section>
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  z-index: 12;
  inset: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  place-items: center;
  padding: 20px;
  background: rgba(4, 9, 12, 0.74);
  backdrop-filter: blur(6px);
}

.files-dialog {
  display: flex;
  flex-direction: column;
  width: min(1260px, 100%);
  height: min(850px, 100%);
  border: 1px solid var(--border-strong);
  border-radius: 14px;
  background: var(--header-bg);
  box-shadow: 0 24px 80px rgba(0, 0, 0, 0.48);
  overflow: hidden;
}

.files-dialog:focus {
  outline: none;
}

.files-header {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--border);
}

.breadcrumbs {
  display: flex;
  align-items: center;
  gap: 3px;
  flex: 1;
  min-width: 0;
  overflow-x: auto;
  font-family: Menlo, monospace;
  font-size: 11.5px;
  scrollbar-width: none;
}

.crumb-sep {
  color: var(--muted);
  opacity: 0.5;
}

.crumb-btn {
  padding: 2px 5px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  font: inherit;
  white-space: nowrap;
}

.crumb-btn:hover {
  background: var(--accent-soft);
  color: var(--text);
}

.crumb-btn.current {
  color: var(--text);
  font-weight: 700;
}

.header-pill {
  padding: 4px 9px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--pane-bg);
  color: var(--muted);
  cursor: pointer;
  font: inherit;
  font-size: 11px;
  font-weight: 700;
  white-space: nowrap;
}

.header-pill:hover:not(:disabled) {
  border-color: var(--accent);
  color: var(--text);
}

.header-pill:disabled {
  opacity: 0.45;
  cursor: default;
}

.header-pill.active {
  border-color: var(--accent-border);
  background: var(--accent-soft);
  color: var(--accent);
}

.handoff-pill {
  border-color: rgba(0, 202, 145, 0.45);
  color: #00ca91;
}

.handoff-pill.active {
  border-color: #00ca91;
  background: rgba(0, 202, 145, 0.16);
  color: #00ca91;
}

.icon-btn {
  display: inline-grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border: 1px solid var(--border-strong);
  border-radius: 7px;
  background: var(--pane-bg);
  color: var(--muted);
  cursor: pointer;
  font: inherit;
  font-size: 14px;
}

.icon-btn:hover:not(:disabled) {
  border-color: var(--accent);
  color: var(--text);
}

.icon-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.files-body {
  display: flex;
  flex: 1;
  min-height: 0;
}

.files-sidebar {
  display: flex;
  flex: 0 0 280px;
  flex-direction: column;
  min-height: 0;
  border-right: 1px solid var(--border);
  background: var(--pane-bg);
}

.filter-box {
  padding: 8px;
  border-bottom: 1px solid var(--border);
}

.filter-box input {
  width: 100%;
  box-sizing: border-box;
  padding: 6px 9px;
  border: 1px solid var(--border-strong);
  border-radius: 7px;
  background: var(--bg);
  color: var(--text);
  font: inherit;
  font-size: 11.5px;
}

.filter-box input:focus {
  outline: none;
  border-color: var(--accent);
}

.tree-list {
  flex: 1;
  min-height: 0;
  margin: 0;
  padding: 6px 0;
  list-style: none;
  overflow-y: auto;
}

.tree-row {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 8px;
  color: var(--text);
  cursor: pointer;
  font-size: 12px;
  user-select: none;
}

.tree-row:hover {
  background: rgba(255, 255, 255, 0.04);
}

.tree-row.selected {
  background: var(--accent-soft);
  color: var(--accent);
  font-weight: 600;
}

.tree-row.hidden {
  opacity: 0.72;
}

.tree-glyph {
  width: 12px;
  color: var(--muted);
  font-size: 10px;
  text-align: center;
}

.tree-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tree-name.is-dir {
  color: var(--accent-alt);
  font-weight: 600;
}

.tree-meta {
  color: var(--muted);
  font-family: Menlo, monospace;
  font-size: 10px;
  opacity: 0.75;
}

.tree-actions {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  opacity: 0;
}

.tree-row:hover .tree-actions,
.tree-row:focus-within .tree-actions {
  opacity: 1;
}

.tree-action {
  padding: 1px 4px;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  font-size: 11px;
}

.tree-action:hover {
  background: var(--accent-soft);
  color: var(--accent);
}

.sidebar-state {
  padding: 16px;
  color: var(--muted);
  font-size: 12px;
  text-align: center;
}

.sidebar-state--error {
  color: #fda4af;
}

.sidebar-truncated {
  margin: 0;
  padding: 6px 10px;
  border-top: 1px solid var(--border);
  color: var(--muted);
  font-size: 10.5px;
}
</style>
