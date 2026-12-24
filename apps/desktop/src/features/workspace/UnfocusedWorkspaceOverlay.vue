<script setup lang="ts">
import type { UnfocusedWorkspaceDisplay } from './unfocused-overlay.ts';

defineProps<{
  display: UnfocusedWorkspaceDisplay;
}>();
</script>

<template>
  <Transition name="unfocused-overlay">
    <div v-if="display.visible" class="unfocused-backdrop" aria-hidden="true">
      <div class="unfocused-card">
        <span class="unfocused-kicker">{{ display.kicker }}</span>
        <p class="unfocused-title">{{ display.title }}</p>
        <div class="unfocused-meta">
          <span class="unfocused-subtitle">{{ display.subtitle }}</span>
          <span v-if="display.dirty" class="unfocused-badge unfocused-badge--dirty">
            • sin guardar
          </span>
          <span v-if="display.attentionLabel" class="unfocused-badge unfocused-badge--attention">
            ● {{ display.attentionLabel }}
          </span>
        </div>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.unfocused-backdrop {
  position: fixed;
  z-index: 25;
  inset: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  place-items: center;
  padding: 24px;
  background: rgba(4, 9, 12, 0.58);
  backdrop-filter: blur(3px);
  pointer-events: none;
  user-select: none;
}

.unfocused-card {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
  max-width: min(820px, calc(100% - 32px));
  padding: clamp(24px, 4vw, 44px) clamp(28px, 5vw, 56px);
  border: 1px solid var(--accent-border);
  border-radius: 20px;
  background: rgba(17, 26, 32, 0.92);
  box-shadow: 0 24px 80px rgba(0, 0, 0, 0.55);
  text-align: center;
}

.unfocused-kicker {
  color: var(--accent);
  font-size: 12px;
  font-weight: 800;
  letter-spacing: 0.2em;
}

.unfocused-title {
  margin: 0;
  color: var(--text);
  font-size: clamp(28px, 6vw, 68px);
  font-weight: 800;
  line-height: 1.08;
  letter-spacing: -0.02em;
  word-break: break-word;
  overflow-wrap: anywhere;
}

.unfocused-meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: center;
  gap: 8px;
  margin-top: 4px;
}

.unfocused-subtitle {
  color: var(--muted);
  font-family: Menlo, 'JetBrains Mono', monospace;
  font-size: 12px;
}

.unfocused-badge {
  padding: 2px 9px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 700;
  white-space: nowrap;
}

.unfocused-badge--dirty {
  background: rgba(250, 204, 21, 0.14);
  color: var(--warning);
}

.unfocused-badge--attention {
  background: var(--accent-soft);
  color: var(--accent);
}

.unfocused-overlay-enter-active {
  transition: opacity var(--duration-medium) var(--ease-enter);
}

.unfocused-overlay-leave-active {
  transition: opacity var(--duration-fast) var(--ease-exit);
}

.unfocused-overlay-enter-active .unfocused-card {
  transition:
    opacity var(--duration-medium) var(--ease-enter),
    transform var(--duration-medium) var(--ease-enter);
}

.unfocused-overlay-leave-active .unfocused-card {
  transition:
    opacity var(--duration-fast) var(--ease-exit),
    transform var(--duration-fast) var(--ease-exit);
}

.unfocused-overlay-enter-from,
.unfocused-overlay-leave-to {
  opacity: 0;
}

.unfocused-overlay-enter-from .unfocused-card,
.unfocused-overlay-leave-to .unfocused-card {
  opacity: 0;
  transform: scale(0.96);
}

@media (prefers-reduced-motion: reduce) {
  .unfocused-overlay-enter-active .unfocused-card,
  .unfocused-overlay-leave-active .unfocused-card {
    transition: opacity var(--duration-fast) var(--ease-enter);
  }

  .unfocused-overlay-enter-from .unfocused-card,
  .unfocused-overlay-leave-to .unfocused-card {
    transform: none;
  }
}
</style>
