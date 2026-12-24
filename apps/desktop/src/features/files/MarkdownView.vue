<script setup lang="ts">
import { computed, ref } from 'vue';
import MarkdownInlineRun from './MarkdownInlineRun.vue';
import { parseMarkdown, type MarkdownAlertKind } from './markdown.ts';
import { languageFromFileName, tokenizeCodeLine, type CodeLanguage } from './syntax.ts';

const props = defineProps<{
  source: string;
}>();

const emit = defineEmits<{
  openHref: [href: string];
  copyCode: [code: string];
}>();

const blocks = computed(() => parseMarkdown(props.source));
const copiedIndex = ref<number | null>(null);

const ALERT_LABELS: Record<MarkdownAlertKind, string> = {
  note: 'Nota',
  tip: 'Consejo',
  important: 'Importante',
  warning: 'Aviso',
  caution: 'Precaución',
};

function codeLang(hint: string): CodeLanguage {
  const clean = hint.trim().toLowerCase();
  if (!clean) return 'plain';
  return languageFromFileName(`file.${clean}`);
}

function copyBlock(index: number, code: string) {
  emit('copyCode', code);
  copiedIndex.value = index;
  window.setTimeout(() => {
    if (copiedIndex.value === index) copiedIndex.value = null;
  }, 1600);
}
</script>

<template>
  <article class="md-doc">
    <template v-for="(block, index) in blocks" :key="index">
      <h1 v-if="block.kind === 'heading' && block.level === 1" class="md-h1">
        <MarkdownInlineRun :nodes="block.inlines" @open-href="(h) => emit('openHref', h)" />
      </h1>
      <h2 v-else-if="block.kind === 'heading' && block.level === 2" class="md-h2">
        <MarkdownInlineRun :nodes="block.inlines" @open-href="(h) => emit('openHref', h)" />
      </h2>
      <h3 v-else-if="block.kind === 'heading' && block.level === 3" class="md-h3">
        <MarkdownInlineRun :nodes="block.inlines" @open-href="(h) => emit('openHref', h)" />
      </h3>
      <h4 v-else-if="block.kind === 'heading'" class="md-h4">
        <MarkdownInlineRun :nodes="block.inlines" @open-href="(h) => emit('openHref', h)" />
      </h4>

      <p v-else-if="block.kind === 'paragraph'" class="md-p">
        <MarkdownInlineRun :nodes="block.inlines" @open-href="(h) => emit('openHref', h)" />
      </p>

      <hr v-else-if="block.kind === 'hr'" class="md-hr" />

      <blockquote
        v-else-if="block.kind === 'blockquote'"
        class="md-quote"
        :class="block.alert && `md-alert--${block.alert}`"
      >
        <strong v-if="block.alert" class="md-alert-label">{{ ALERT_LABELS[block.alert] }}</strong>
        <p v-for="(para, pIdx) in block.paragraphs" :key="pIdx">
          <MarkdownInlineRun :nodes="para" @open-href="(h) => emit('openHref', h)" />
        </p>
      </blockquote>

      <div v-else-if="block.kind === 'code'" class="md-code-wrap">
        <div class="md-code-bar">
          <span class="md-code-lang">{{ block.language || 'texto' }}</span>
          <button class="md-copy-btn" type="button" @click="copyBlock(index, block.code)">
            {{ copiedIndex === index ? 'Copiado' : 'Copiar' }}
          </button>
        </div>
        <pre class="md-pre"><code><span
          v-for="(line, lIdx) in block.code.split('\n')"
          :key="lIdx"
          class="md-code-line"
        ><span
          v-for="(tok, tIdx) in tokenizeCodeLine(line, codeLang(block.language))"
          :key="tIdx"
          :class="tok.kind !== 'plain' ? `tok-${tok.kind}` : undefined"
        >{{ tok.text }}</span>{{ '\n' }}</span></code></pre>
      </div>

      <div v-else-if="block.kind === 'table'" class="md-table-wrap">
        <table class="md-table">
          <thead>
            <tr>
              <th
                v-for="(cell, cIdx) in block.headers"
                :key="cIdx"
                :style="
                  block.alignments[cIdx]
                    ? { textAlign: block.alignments[cIdx] ?? undefined }
                    : undefined
                "
              >
                <MarkdownInlineRun :nodes="cell" @open-href="(h) => emit('openHref', h)" />
              </th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(row, rIdx) in block.rows" :key="rIdx">
              <td
                v-for="(cell, cIdx) in row"
                :key="cIdx"
                :style="
                  block.alignments[cIdx]
                    ? { textAlign: block.alignments[cIdx] ?? undefined }
                    : undefined
                "
              >
                <MarkdownInlineRun :nodes="cell" @open-href="(h) => emit('openHref', h)" />
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <component
        :is="block.ordered ? 'ol' : 'ul'"
        v-else-if="block.kind === 'list'"
        class="md-list"
        :class="{ 'md-list--ordered': block.ordered }"
      >
        <li
          v-for="(item, itemIdx) in block.items"
          :key="itemIdx"
          class="md-li"
          :class="{ 'md-li--task': item.checked !== null }"
        >
          <span
            v-if="item.checked !== null"
            class="md-check"
            :class="{ checked: item.checked }"
            aria-hidden="true"
            >{{ item.checked ? '✓' : '' }}</span
          >
          <span class="md-li-body">
            <span :class="{ 'md-task-done': item.checked === true }">
              <MarkdownInlineRun :nodes="item.inlines" @open-href="(h) => emit('openHref', h)" />
            </span>
            <ul v-if="item.children.length" class="md-sublist">
              <li
                v-for="(child, cIdx) in item.children"
                :key="cIdx"
                class="md-li"
                :class="{ 'md-li--task': child.checked !== null }"
              >
                <span
                  v-if="child.checked !== null"
                  class="md-check"
                  :class="{ checked: child.checked }"
                  aria-hidden="true"
                  >{{ child.checked ? '✓' : '' }}</span
                >
                <span class="md-li-body" :class="{ 'md-task-done': child.checked === true }">
                  <MarkdownInlineRun
                    :nodes="child.inlines"
                    @open-href="(h) => emit('openHref', h)"
                  />
                </span>
              </li>
            </ul>
          </span>
        </li>
      </component>
    </template>
  </article>
</template>

<style scoped>
.md-doc {
  max-width: 860px;
  margin: 0 auto;
  padding: 20px 26px 40px;
  color: var(--text);
  font-size: 13.5px;
  line-height: 1.65;
  user-select: text;
}

.md-h1 {
  margin: 0 0 14px;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--border);
  font-size: 22px;
  font-weight: 800;
  letter-spacing: -0.01em;
}

.md-h2 {
  margin: 22px 0 10px;
  padding-bottom: 5px;
  border-bottom: 1px solid var(--border);
  color: var(--accent);
  font-size: 16px;
  font-weight: 750;
}

.md-h3 {
  margin: 18px 0 8px;
  font-size: 14.5px;
  font-weight: 700;
}

.md-h4 {
  margin: 14px 0 6px;
  color: var(--muted);
  font-size: 13px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
}

.md-p {
  margin: 0 0 11px;
}

.md-hr {
  margin: 18px 0;
  border: 0;
  border-top: 1px solid var(--border);
}

.md-quote {
  margin: 12px 0;
  padding: 10px 14px;
  border-left: 3px solid var(--accent);
  border-radius: 0 8px 8px 0;
  background: var(--pane-bg);
  color: var(--muted);
}

.md-quote p {
  margin: 0;
}

.md-quote p + p {
  margin-top: 6px;
}

.md-alert-label {
  display: block;
  margin-bottom: 4px;
  color: var(--accent);
  font-size: 11px;
  font-weight: 800;
  letter-spacing: 0.06em;
  text-transform: uppercase;
}

.md-alert--tip {
  border-left-color: #00ca91;
}

.md-alert--tip .md-alert-label {
  color: #00ca91;
}

.md-alert--important {
  border-left-color: #a78bfa;
}

.md-alert--important .md-alert-label {
  color: #c4b5fd;
}

.md-alert--warning {
  border-left-color: #f59e0b;
}

.md-alert--warning .md-alert-label {
  color: #fbbf24;
}

.md-alert--caution {
  border-left-color: #f43f5e;
}

.md-alert--caution .md-alert-label {
  color: #fda4af;
}

.md-list {
  margin: 0 0 12px;
  padding-left: 20px;
}

.md-list--ordered {
  list-style-type: decimal;
}

.md-sublist {
  margin: 5px 0 2px;
  padding-left: 18px;
}

.md-li {
  margin: 4px 0;
}

.md-li--task {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  margin-left: -18px;
  list-style: none;
}

.md-li-body {
  flex: 1;
  min-width: 0;
}

.md-check {
  display: inline-grid;
  flex: 0 0 auto;
  place-items: center;
  width: 15px;
  height: 15px;
  margin-top: 3px;
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  background: var(--pane-bg);
  font-size: 10px;
  font-weight: 800;
  line-height: 1;
}

.md-check.checked {
  border-color: rgba(0, 202, 145, 0.7);
  background: rgba(0, 202, 145, 0.18);
  color: #00ca91;
}

.md-task-done {
  color: var(--muted);
}

.md-code-wrap {
  margin: 12px 0;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--pane-bg);
  overflow: hidden;
}

.md-code-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 5px 10px;
  border-bottom: 1px solid var(--border);
  background: rgba(255, 255, 255, 0.02);
}

.md-code-lang {
  color: var(--muted);
  font-family: Menlo, monospace;
  font-size: 10px;
  font-weight: 700;
  text-transform: uppercase;
}

.md-copy-btn {
  padding: 2px 7px;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  font: inherit;
  font-size: 10px;
  font-weight: 700;
}

.md-copy-btn:hover {
  border-color: var(--accent);
  color: var(--text);
}

.md-pre {
  margin: 0;
  padding: 11px 13px;
  overflow-x: auto;
  font-family: Menlo, monospace;
  font-size: 12px;
  line-height: 1.5;
}

.md-table-wrap {
  margin: 12px 0;
  overflow-x: auto;
  border: 1px solid var(--border);
  border-radius: 8px;
}

.md-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12.5px;
}

.md-table th,
.md-table td {
  padding: 7px 10px;
  border-bottom: 1px solid var(--border);
  text-align: left;
}

.md-table th {
  background: var(--pane-bg);
  color: var(--text);
  font-weight: 700;
}

.md-table tbody tr:last-child td {
  border-bottom: 0;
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
