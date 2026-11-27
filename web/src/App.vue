<script setup lang="ts">
import icon from "../../assets/icon.svg";
import { strings } from "./strings";
</script>

<template>
  <header class="app-bar">
    <div class="wordmark">
      <img :src="icon" alt="" width="24" height="24" />{{ strings.brand }}
    </div>
  </header>
  <main>
    <RouterView :key="$route.fullPath" />
  </main>
</template>

<style scoped>
.app-bar {
  background: var(--surface);
  border-bottom: 1px solid var(--line);
}
.wordmark,
main {
  max-width: 74rem;
  margin-inline: auto;
  padding-inline: clamp(1rem, 4vw, 3rem);
}
.wordmark {
  height: 3.75rem;
  display: flex;
  align-items: center;
  gap: 0.65rem;
  font-weight: 650;
  font-size: 1.25rem;
}
main {
  padding-block: clamp(1.5rem, 5vw, 3.5rem);
}
</style>
