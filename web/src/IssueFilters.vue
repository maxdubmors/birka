<script setup lang="ts">
import {
  DropdownMenuRoot,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuCheckboxItem,
  DropdownMenuItemIndicator,
} from "reka-ui";
import { computed, onBeforeUnmount, ref, useTemplateRef, watch } from "vue";
import { useRoute, useRouter, type LocationQueryRaw } from "vue-router";
import { actorText, actorTitle, type Actor, type IssueList } from "./list";
import {
  searchIssueNumber,
  selectIssue,
  withQuery,
  type ListFilters,
} from "./routes";
import { shortcutTitle } from "./shortcuts";
import { strings } from "./strings";

const props = defineProps<{
  filters: ListFilters;
  labelAliases?: Record<string, string>;
  formerAssignee?: Actor;
  options: IssueList["filter_options"];
}>();
const hideClosed = defineModel<boolean>("hideClosed", { required: true });
const route = useRoute();
const router = useRouter();
const text = ref(props.filters.q);
const input = useTemplateRef<HTMLInputElement>("input");
const emit = defineEmits<{ searchFocus: [focused: boolean] }>();
onBeforeUnmount(() => {
  emit("searchFocus", false);
});
const selectedLabels = computed(() => {
  const aliases = new Map(Object.entries(props.labelAliases ?? {}));
  return new Set(props.filters.labels.map((name) => aliases.get(name) ?? name));
});
// A bookmark can still name a Label or Actor that has left the Project.
const labels = computed(() => [
  ...new Set([...props.options.labels, ...selectedLabels.value]),
]);
const assignees = computed(() => {
  const choices = props.options.assignees;
  const full = props.filters.assignee;
  if (!full || choices.some((actor) => actor.full === full)) return choices;
  const former = props.formerAssignee;
  return [...choices, former?.full === full ? former : { full, short: full }];
});

const selectedActor = computed(() =>
  assignees.value.find((actor) => actor.full === props.filters.assignee),
);

function changeFilter(patch: LocationQueryRaw) {
  void router.push(withQuery(route, patch));
}

function setLabel(name: string, checked: boolean) {
  const selected = new Set(selectedLabels.value);
  if (checked) selected.add(name);
  else selected.delete(name);
  changeFilter({ label: [...selected] });
}

const anyAssignee = Symbol("any assignee");
const assignee = computed<string | typeof anyAssignee>({
  get: () => props.filters.assignee ?? anyAssignee,
  set: (value) => {
    changeFilter({ assignee: value === anyAssignee ? undefined : value });
  },
});

watch([() => props.filters.q, () => route.query.issue], ([q, issue]) => {
  // Keep the typed prefix and digits while the number's panel is open.
  if (!q && issue && issue === searchIssueNumber(text.value)) return;
  text.value = q;
});

function search(value: string) {
  const number = searchIssueNumber(value);
  // A number opens its panel. Typing past a number closes the panel it opened.
  const issue =
    number ?? (searchIssueNumber(text.value) ? undefined : route.query.issue);
  text.value = value;
  // Typing replaces the history entry, so Back leaves the search in one step.
  void router.replace(
    withQuery(route, { q: number ? undefined : value || undefined, issue }),
  );
}

function focus() {
  const field = input.value;
  if (!field) return;
  field.focus();
  void closeCoveringPanel(field);
}

// Wide layouts let the panel stay open. Dismiss it if it covers the search
// field. A panel still sliding in covers the field only once it settles, and
// the field already has the focus, so typing does not wait.
async function closeCoveringPanel(field: HTMLInputElement) {
  // A function, because the route can change while the transitions run.
  const panelOpen = () => route.query.issue !== undefined;
  if (!panelOpen()) return;
  await Promise.allSettled(
    document.getAnimations().map((running) => running.finished),
  );
  if (!panelOpen() || document.activeElement !== field) return;
  const { left, top, width, height } = field.getBoundingClientRect();
  if (document.elementFromPoint(left + width / 2, top + height / 2) !== field)
    void router.push(selectIssue(route));
}

defineExpose({
  focus,
  clear: () => {
    search("");
  },
});
</script>

<template>
  <div class="filters" role="search">
    <input
      ref="input"
      type="search"
      :title="shortcutTitle('focusSearch')"
      :aria-label="strings.search"
      :placeholder="strings.search"
      :value="text"
      @focus="emit('searchFocus', true)"
      @blur="emit('searchFocus', false)"
      @input="search(($event.target as HTMLInputElement).value)"
    />
    <DropdownMenuRoot :modal="false">
      <DropdownMenuTrigger
        class="control"
        :aria-label="strings.labels"
        :disabled="!labels.length"
      >
        {{ strings.labels }}
        <span v-if="selectedLabels.size">({{ selectedLabels.size }})</span>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        class="label-menu"
        align="start"
        :side-offset="4"
        :aria-label="strings.labels"
      >
        <DropdownMenuCheckboxItem
          v-for="name in labels"
          :key="name"
          class="label-option"
          :model-value="selectedLabels.has(name)"
          @select.prevent
          @update:model-value="setLabel(name, $event)"
        >
          <span class="check" aria-hidden="true">
            <DropdownMenuItemIndicator>✓</DropdownMenuItemIndicator>
          </span>
          {{ name }}
        </DropdownMenuCheckboxItem>
      </DropdownMenuContent>
    </DropdownMenuRoot>
    <select
      v-model="assignee"
      class="control"
      :aria-label="strings.assignee"
      :title="selectedActor ? actorTitle(selectedActor) : undefined"
    >
      <option :value="anyAssignee">{{ strings.anyAssignee }}</option>
      <option value="">{{ strings.unassigned }}</option>
      <optgroup v-if="assignees.length" :label="strings.actors">
        <option
          v-for="actor in assignees"
          :key="actor.full"
          :value="actor.full"
          :title="actorTitle(actor)"
        >
          {{ actorText(actor) }}
        </option>
      </optgroup>
    </select>
    <label class="hide-closed">
      <input v-model="hideClosed" type="checkbox" />{{ strings.hideClosed }}
    </label>
  </div>
</template>

<style scoped>
.filters {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  padding: 10px var(--inset) 12px;
}
input[type="search"],
.control,
.label-menu {
  font: inherit;
  color: var(--ink);
}
input[type="search"] {
  flex: 1 1 12rem;
  min-width: 0;
  height: 32px;
  padding: 0 12px;
  border: 1px solid var(--line);
  border-radius: 8px;
  background: var(--surface);
  font-size: 13px;
}
.control {
  height: 28px;
  max-width: min(18rem, 100%);
  padding: 0 12px;
  border: 0;
  border-radius: 8px;
  background: var(--chrome);
  font-size: var(--text-meta);
  font-weight: 500;
  cursor: pointer;
  box-shadow: inset 0 0 0 1px var(--edge);
  transition:
    background 0.12s,
    transform 0.12s;
}
.control:hover:enabled {
  background: var(--chrome-hover);
}
/* The press shows at once; the release eases back. */
.control:active:enabled {
  background: var(--chrome-press);
  transform: scale(var(--press-scale));
  transition-duration: 0s;
}
.control:disabled {
  color: var(--muted);
  cursor: default;
}
.hide-closed {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--muted);
  font-size: var(--text-meta);
  cursor: pointer;
  accent-color: var(--accent);
}
.label-menu {
  z-index: 2;
  max-height: min(18rem, var(--reka-dropdown-menu-content-available-height));
  max-width: min(24rem, calc(100vw - 2rem));
  overflow: auto;
  padding: 4px;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: var(--surface);
  box-shadow: var(--shadow);
}
.label-option {
  display: flex;
  align-items: baseline;
  gap: 8px;
  padding: 6px 10px;
  border-radius: 6px;
  font-size: 13px;
  cursor: pointer;
  overflow-wrap: anywhere;
}
.label-option[data-highlighted] {
  background: var(--hover);
}
.check {
  width: 1em;
  flex: none;
  color: var(--accent);
}
</style>
