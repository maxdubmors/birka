<script setup lang="ts">
import { computed, ref, useTemplateRef, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import IssueRow from "./IssueRow.vue";
import IssueState from "./IssueState.vue";
import type { GroupKind, IssueList } from "./list";
import { issueNumber, selectIssue } from "./routes";
import { strings } from "./strings";

const props = defineProps<{
  groups: IssueList["groups"];
  project: string;
  now: number;
}>();
const route = useRoute();
const router = useRouter();
const listbox = useTemplateRef("listbox");
const collapsed = ref(new Set<GroupKind>(["closed"]));
const visible = computed(() =>
  props.groups.flatMap((group) =>
    collapsed.value.has(group.kind) ? [] : group.issues,
  ),
);
const cursor = ref<string>();
watch(
  () => route.query.issue,
  (selection) => {
    if (selection !== undefined) cursor.value = issueNumber(selection);
  },
  { immediate: true },
);
const activeIndex = computed(() => {
  const index = visible.value.findIndex(
    (issue) => issue.number === cursor.value,
  );
  return route.query.issue === undefined ? Math.max(0, index) : index;
});
const active = computed(() => visible.value[activeIndex.value]);

function optionId(number: string) {
  return "issue-" + number;
}

function setOpen(kind: GroupKind, open: boolean) {
  if (open) collapsed.value.delete(kind);
  else collapsed.value.add(kind);
}

function focus() {
  listbox.value?.focus({ preventScroll: true });
  if (active.value)
    document
      .getElementById(optionId(active.value.number))
      ?.scrollIntoView({ block: "nearest" });
}

function move(step: 1 | -1) {
  const rows = visible.value;
  const index =
    activeIndex.value < 0 && step < 0 ? rows.length : activeIndex.value;
  const next = rows[Math.max(0, Math.min(rows.length - 1, index + step))];
  if (!next) return;
  cursor.value = next.number;
  focus();
  if (route.query.issue !== undefined)
    void router.replace(selectIssue(route, next.number));
}

function openIssue() {
  if (!active.value) return;
  focus();
  void router.push(selectIssue(route, active.value.number));
}

defineExpose({ focus, move, openIssue, active });
</script>

<template>
  <div
    ref="listbox"
    role="listbox"
    :aria-label="strings.issues"
    tabindex="0"
    :aria-activedescendant="active && optionId(active.number)"
  >
    <details
      v-for="group in groups"
      :key="group.kind"
      :open="!collapsed.has(group.kind)"
      :aria-label="strings[group.kind]"
      @toggle="
        setOpen(group.kind, ($event.currentTarget as HTMLDetailsElement).open)
      "
    >
      <!-- Update the cursor's rows on activation. Native find-in-page can also open the group. -->
      <summary @click.prevent="setOpen(group.kind, collapsed.has(group.kind))">
        <IssueState :kind="group.kind" />{{ strings[group.kind] }}
        <span class="count">({{ group.issues.length }})</span>
      </summary>
      <ul role="presentation">
        <IssueRow
          v-for="issue in group.issues"
          :id="optionId(issue.number)"
          :key="issue.number"
          :issue="issue"
          :project="project"
          :now="now"
          :active="issue.number === active?.number"
        />
      </ul>
    </details>
  </div>
</template>

<style scoped>
/* A ring around the whole list does not show which row the keys act on. */
[role="listbox"]:focus-visible {
  outline: none;
}
[role="listbox"]:focus-visible li[aria-selected="true"] {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
}
summary {
  display: flex;
  align-items: center;
  gap: 0.55rem;
  padding: 0.55rem var(--inset);
  background: var(--page);
  border-bottom: 1px solid var(--line);
  cursor: pointer;
  font-weight: 600;
}
summary::-webkit-details-marker {
  display: none;
}
summary::after {
  content: "";
  width: 0.4rem;
  height: 0.4rem;
  margin-inline-start: auto;
  border: solid var(--muted);
  border-width: 0 1px 1px 0;
  transform: rotate(-45deg);
}
details[open] > summary::after {
  transform: rotate(45deg);
}
.count {
  color: var(--muted);
  font-weight: 450;
  font-variant-numeric: tabular-nums;
}
ul {
  list-style: none;
  margin: 0;
  padding: 0;
}
</style>
