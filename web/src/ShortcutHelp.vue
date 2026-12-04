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
  const element = dialog.value;
  if (!element) return;
  element.showModal();
  // The keys act on the whole dialog, so it takes the focus rather than its
  // close button, which would light up a ring on opening. Chromium ignores
  // autofocus on the dialog itself; tabindex="-1" makes it focusable.
  element.focus();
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
    tabindex="-1"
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
  box-shadow: inset 0 0 0 1px var(--edge);
  transition:
    background 0.12s,
    color 0.12s,
    transform 0.12s;
}
button:hover {
  color: var(--ink);
  background: var(--chrome-hover);
}
/* The press shows at once; the release eases back. */
button:active {
  background: var(--chrome-press);
  transform: scale(var(--press-scale));
  transition-duration: 0s;
}
.help {
  margin-inline-start: auto;
}
dialog {
  width: min(24rem, 92vw);
  padding: 20px 22px;
  border: 0;
  border-radius: 16px;
  background: var(--surface-raised);
  color: var(--ink);
  box-shadow: var(--shadow-overlay);
  opacity: 0;
  transform: scale(var(--enter-scale));
  transition:
    opacity 0.16s ease-out,
    transform 0.2s cubic-bezier(0.2, 0, 0, 1);
}
dialog[open] {
  opacity: 1;
  transform: none;
}
@starting-style {
  dialog[open] {
    opacity: 0;
    transform: scale(var(--enter-scale));
  }
}
dialog:focus-visible {
  outline: none;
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
  background: transparent;
  transition: background-color 0.2s ease-out;
}
dialog[open]::backdrop {
  background: var(--scrim);
}
@starting-style {
  dialog[open]::backdrop {
    background: transparent;
  }
}
/* Leaving the top layer late lets the dialog shrink away along the path it came
   in by. A browser without overlay closes at once rather than draw the dialog
   in the page flow while it fades. */
@supports (overlay: auto) {
  dialog {
    transition:
      opacity 0.16s ease-out,
      transform 0.2s cubic-bezier(0.2, 0, 0, 1),
      overlay 0.2s allow-discrete,
      display 0.2s allow-discrete;
  }
  dialog::backdrop {
    transition:
      background-color 0.2s ease-out,
      overlay 0.2s allow-discrete,
      display 0.2s allow-discrete;
  }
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
  box-shadow: inset 0 0 0 1px var(--edge);
  background: var(--chrome);
  font: 12px var(--font-mono);
}
</style>
