<script setup lang="ts">
// Dev-only chrome, not part of the design: picks the Store that scripts/dev.ts
// serves under /api. The names match the keys of scripts/fixtures.ts.
const states = [
  ["demo", "Demo"],
  ["worst", "Worst case"],
  ["empty", "Empty"],
  ["one", "One"],
  ["1000", "1,000 rows"],
] as const;
const current =
  /(?:^|;\s*)birka-data=([^;]*)/.exec(document.cookie)?.[1] ?? "demo";

function choose(name: string) {
  document.cookie = `birka-data=${name}; path=/; SameSite=Strict`;
  // Each Store binds its own Project, so start from its home page.
  location.assign("/");
}
</script>

<template>
  <div class="dev-data" role="radiogroup" aria-label="Dev data">
    <button
      v-for="[name, label] in states"
      :key="name"
      type="button"
      role="radio"
      :aria-checked="name === current"
      @click="choose(name)"
    >
      {{ label }}
    </button>
  </div>
</template>

<style scoped>
.dev-data {
  position: fixed;
  bottom: 12px;
  left: 50%;
  z-index: 10;
  display: flex;
  gap: 2px;
  padding: 3px;
  border-radius: 999px;
  background: #d4d4d4;
  font:
    12px system-ui,
    sans-serif;
  transform: translateX(-50%);
}
button {
  padding: 4px 10px;
  border: 0;
  border-radius: 999px;
  background: none;
  color: #404040;
  font: inherit;
  white-space: nowrap;
  cursor: pointer;
}
button[aria-checked="true"] {
  background: #fff;
  color: #000;
}
</style>
