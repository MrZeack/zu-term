<script setup lang="ts">
import type { MarkdownInline } from './markdown.ts';

defineProps<{
  nodes: MarkdownInline[];
}>();

const emit = defineEmits<{
  openHref: [href: string];
}>();
</script>

<template>
  <template v-for="(node, idx) in nodes" :key="idx">
    <strong v-if="node.kind === 'strong'">{{ node.text }}</strong>
    <em v-else-if="node.kind === 'em'">{{ node.text }}</em>
    <del v-else-if="node.kind === 'del'">{{ node.text }}</del>
    <code v-else-if="node.kind === 'code'" class="md-inline-code">{{ node.text }}</code>
    <a
      v-else-if="node.kind === 'link'"
      class="md-link"
      href="#"
      :title="node.href"
      @click.prevent="emit('openHref', node.href)"
      >{{ node.label }}</a
    >
    <template v-else>{{ node.text }}</template>
  </template>
</template>

<style scoped>
.md-inline-code {
  padding: 1px 5px;
  border: 1px solid var(--border);
  border-radius: 5px;
  background: var(--pane-bg);
  color: var(--accent);
  font-family: Menlo, monospace;
  font-size: 0.88em;
}

.md-link {
  color: var(--accent);
  text-decoration: underline;
  text-decoration-color: var(--accent-border);
  text-underline-offset: 2px;
  cursor: pointer;
}

.md-link:hover {
  color: var(--accent-alt);
  text-decoration-color: var(--accent-alt);
}
</style>
