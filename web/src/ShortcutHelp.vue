<script setup lang="ts">
import { onBeforeUnmount, useTemplateRef } from "vue";
import { commands, shortcutKeys, shortcutTitle } from "./shortcuts";
import { strings } from "./strings";

const dialog = useTemplateRef("dialog");
const emit = defineEmits<{ toggle: [open: boolean] }>();
onBeforeUnmount(() => {
  emit("toggle", false);
});
function show() {
  dialog.value?.showModal();
  emit("toggle", true);
}
function close() {
  dialog.value?.close();
  emit("toggle", false);
}
defineExpose({ show, close });
</script>

<template>
  <button
    type="button"
    class="help"
    :aria-label="strings.showHelp"
    :title="shortcutTitle('showHelp')"
    @click="show"
  >
    ?
  </button>
  <dialog
    ref="dialog"
    aria-labelledby="shortcuts-heading"
    @cancel.prevent="close"
  >
    <header>
      <h2 id="shortcuts-heading">{{ strings.showHelp }}</h2>
      <button
        type="button"
        :aria-label="strings.closeHelp"
        :title="shortcutTitle('closeHelp')"
        @click="close"
      >
        ×
      </button>
    </header>
    <dl>
      <template v-for="{ id } in commands" :key="id">
        <dt>{{ strings[id] }}</dt>
        <dd>
          <kbd>{{ shortcutKeys(id) }}</kbd>
        </dd>
      </template>
    </dl>
  </dialog>
</template>

<style scoped>
button {
  border: 1px solid var(--line);
  border-radius: 4px;
  background: var(--surface);
  color: var(--muted);
  font: inherit;
  cursor: pointer;
  min-width: 2rem;
}
.help {
  margin-inline-start: auto;
}
dialog {
  width: min(24rem, 92vw);
  padding: 1.2rem;
  border: 1px solid var(--line);
  border-radius: 6px;
  background: var(--surface);
  color: var(--ink);
}
dialog::backdrop {
  background: #0005;
}
header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
h2 {
  margin: 0;
  font-size: 1.1rem;
}
dl {
  display: grid;
  grid-template-columns: 1fr auto;
  gap: 0.5rem 1rem;
  margin-bottom: 0;
}
dd {
  margin: 0;
  text-align: end;
}
</style>
