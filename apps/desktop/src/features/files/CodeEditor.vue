<script setup lang="ts">
import { gotoLine, openSearchPanel } from '@codemirror/search';
import { Compartment, EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { onBeforeUnmount, onMounted, useTemplateRef, watch } from 'vue';
import {
  createEditorBaseExtensions,
  cursorInfoFromState,
  editorLanguageFromFileName,
  languageExtensionFor,
  selectionForTargetLocation,
  type EditorCursorInfo,
  type EditorTargetLocation,
} from './editor-config.ts';

const props = defineProps<{
  modelValue: string;
  fileName: string;
  wrapLines: boolean;
  targetLocation?: EditorTargetLocation | null | undefined;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: string];
  save: [];
  cursorChange: [info: EditorCursorInfo];
}>();

const host = useTemplateRef<HTMLDivElement>('host');
const languageCompartment = new Compartment();
const wrapCompartment = new Compartment();
let view: EditorView | null = null;

function focus() {
  view?.focus();
}

function openSearch() {
  if (!view) return;
  openSearchPanel(view);
}

function openGotoLine() {
  if (!view) return;
  gotoLine(view);
}

function applyTargetLocation(location: EditorTargetLocation | null | undefined) {
  if (!view || !location) return;
  const range = selectionForTargetLocation(view.state.doc, location);
  view.dispatch({
    selection: range,
    effects: EditorView.scrollIntoView(range.anchor, { y: 'center' }),
  });
  view.focus();
}

defineExpose({ focus, openSearch, openGotoLine });

onMounted(() => {
  if (!host.value) return;
  const lang = editorLanguageFromFileName(props.fileName);
  const state = EditorState.create({
    doc: props.modelValue,
    extensions: [
      ...createEditorBaseExtensions({ onSave: () => emit('save') }),
      languageCompartment.of(languageExtensionFor(lang)),
      wrapCompartment.of(props.wrapLines ? EditorView.lineWrapping : []),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) {
          emit('update:modelValue', update.state.doc.toString());
        }
        if (update.docChanged || update.selectionSet) {
          emit('cursorChange', cursorInfoFromState(update.state));
        }
      }),
    ],
  });
  view = new EditorView({ state, parent: host.value });
  applyTargetLocation(props.targetLocation);
  emit('cursorChange', cursorInfoFromState(view.state));
  view.focus();
});

watch(
  () => props.targetLocation,
  (location) => {
    applyTargetLocation(location);
  },
);

watch(
  () => props.modelValue,
  (next) => {
    if (!view) return;
    const current = view.state.doc.toString();
    if (next === current) return;
    view.dispatch({
      changes: { from: 0, to: current.length, insert: next },
    });
  },
);

watch(
  () => props.fileName,
  (name) => {
    if (!view) return;
    const lang = editorLanguageFromFileName(name);
    view.dispatch({
      effects: languageCompartment.reconfigure(languageExtensionFor(lang)),
    });
  },
);

watch(
  () => props.wrapLines,
  (wrap) => {
    if (!view) return;
    view.dispatch({
      effects: wrapCompartment.reconfigure(wrap ? EditorView.lineWrapping : []),
    });
  },
);

onBeforeUnmount(() => {
  view?.destroy();
  view = null;
});
</script>

<template>
  <div ref="host" class="code-editor" aria-label="Editor de texto" />
</template>

<style scoped>
.code-editor {
  flex: 1;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}
</style>
