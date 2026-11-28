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
import type { Actor, IssueList } from "./list";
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
  if (route.query.issue === undefined) return;
  // Wide layouts let the panel stay open. Dismiss it if it covers the search field.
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
      :title="filters.assignee || undefined"
    >
      <option :value="anyAssignee">{{ strings.anyAssignee }}</option>
      <option value="">{{ strings.unassigned }}</option>
      <optgroup v-if="assignees.length" :label="strings.actors">
        <option
          v-for="actor in assignees"
          :key="actor.full"
          :value="actor.full"
          :title="actor.full"
        >
          {{ actor.short }}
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
  gap: 0.55rem;
  padding: 0.75rem var(--inset);
  border-bottom: 1px solid var(--line);
}
input[type="search"],
.control,
.label-menu {
  font: inherit;
  color: var(--ink);
  background: var(--surface);
  border: 1px solid var(--line);
  border-radius: 5px;
  padding: 0.35rem 0.65rem;
}
input[type="search"] {
  flex: 1 1 12rem;
  min-width: 0;
}
.control {
  cursor: pointer;
  max-width: min(18rem, 100%);
}
.hide-closed {
  display: inline-flex;
  align-items: center;
  gap: 0.3rem;
  color: var(--muted);
  cursor: pointer;
}
.label-menu {
  z-index: 2;
  max-height: min(18rem, var(--reka-dropdown-menu-content-available-height));
  max-width: min(24rem, calc(100vw - 2rem));
  overflow: auto;
  padding: 0.25rem;
}
.label-option {
  display: flex;
  align-items: baseline;
  gap: 0.45rem;
  padding: 0.3rem 0.55rem;
  border-radius: 3px;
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
