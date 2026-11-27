<script setup lang="ts">
import type { IssueList } from "./list";
import { strings } from "./strings";
defineProps<{ state: IssueList["issues"][number]["state"] }>();
</script>

<template>
  <span>
    <svg
      aria-hidden="true"
      width="13"
      height="13"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
    >
      <circle cx="8" cy="8" r="6" />
      <path v-if="state === 'closed'" d="m5 8 2 2 4-4" />
    </svg>
    {{ strings[state] }}
  </span>
</template>

<style scoped>
span {
  display: inline-flex;
  align-items: center;
  gap: 0.4rem;
  color: var(--muted);
}
svg {
  color: var(--accent);
}
</style>
