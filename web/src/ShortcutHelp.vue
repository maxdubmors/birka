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
// closedby="any" turns a backdrop click into a cancel; Safari lacks it, so
// there a click that lands on the dialog itself outside its box closes it.
const nativeLightDismiss = "closedBy" in HTMLDialogElement.prototype;
function dismiss(event: MouseEvent) {
  const element = dialog.value;
  if (nativeLightDismiss || !element || event.target !== element) return;
  const box = element.getBoundingClientRect();
  const inside =
    box.left <= event.clientX &&
    event.clientX <= box.right &&
    box.top <= event.clientY &&
    event.clientY <= box.bottom;
  if (!inside) close();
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
    closedby="any"
    @cancel.prevent="close"
    @click="dismiss"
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
  min-width: 28px;
  height: 28px;
  border: 0;
  border-radius: 8px;
  background: var(--chrome);
  color: var(--muted);
  font: inherit;
  cursor: pointer;
  transition:
    background 0.12s,
    color 0.12s;
}
button:hover {
  color: var(--ink);
  background: var(--chrome-hover);
}
.help {
  margin-inline-start: auto;
}
dialog {
  width: min(24rem, 92vw);
  padding: 20px 22px;
  border: 0;
  border-radius: 16px;
  background: var(--surface);
  color: var(--ink);
  box-shadow: var(--shadow-overlay);
}
/* Wheels over the dialog or its backdrop stay off the page. Both need to be
   scroll containers for overscroll-behavior to apply; Safari still lets a
   dialog without overflow pass the scroll on. */
dialog:modal {
  overscroll-behavior: contain;
}
dialog::backdrop {
  overflow: hidden;
  overscroll-behavior: contain;
  background: rgb(20 18 14 / 32%);
}
header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
h2 {
  margin: 0;
  font-size: 16px;
  font-weight: 600;
}
dl {
  display: grid;
  grid-template-columns: 1fr auto;
  align-items: center;
  gap: 8px 16px;
  margin: 16px 0 0;
}
dd {
  margin: 0;
  text-align: end;
}
kbd {
  padding: 1px 6px;
  border-radius: 6px;
  background: var(--chrome);
  font: 12px var(--font-mono);
}
</style>
