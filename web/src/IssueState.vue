<script setup lang="ts">
import type { GroupKind } from "./list";
defineProps<{ kind: GroupKind }>();
</script>

<template>
  <svg
    :class="kind"
    aria-hidden="true"
    width="15"
    height="15"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    stroke-width="1.5"
  >
    <circle cx="8" cy="8" r="6" />
    <path
      v-if="kind === 'in_progress'"
      d="M8 2a6 6 0 0 1 0 12Z"
      fill="currentColor"
    />
    <path v-else-if="kind === 'blocked'" d="M5 8h6" />
    <path v-else-if="kind === 'closed'" d="m5 8 2 2 4-4" />
  </svg>
</template>

<style scoped>
.frontier {
  color: var(--muted);
}
.in_progress {
  color: light-dark(#996808, #e2ba67);
}
.blocked {
  color: light-dark(#ab503d, #e69883);
}
.closed {
  color: var(--accent);
}
</style>
