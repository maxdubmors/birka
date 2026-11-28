<script setup lang="ts">
import { useRoute } from "vue-router";
import type { IssueRow } from "./list";
import { selectIssue, treePath } from "./routes";
import { shortcutTitle } from "./shortcuts";
import { strings } from "./strings";
import { absoluteTime, relativeTime } from "./time";

defineProps<{
  issue: IssueRow;
  project: string;
  now: number;
  active: boolean;
}>();
const route = useRoute();
</script>

<template>
  <li role="option" :aria-selected="active">
    <RouterLink
      :to="selectIssue(route, issue.number)"
      :aria-current-value="
        route.query.issue === issue.number ? 'true' : 'false'
      "
      class="issue-link"
      :title="shortcutTitle('openIssue')"
      tabindex="-1"
    >
      <span class="number">#{{ issue.number }}</span>
      <span>{{ issue.title }}</span>
    </RouterLink>
    <RouterLink
      v-if="issue.children.total"
      :to="treePath(project, issue.number)"
      class="chip children"
      :title="shortcutTitle('openChildren')"
      :tabindex="active ? 0 : -1"
      :aria-label="
        strings.children(
          issue.title,
          issue.children.closed,
          issue.children.total,
        )
      "
    >
      <span aria-hidden="true">▸</span> {{ issue.children.closed }}/{{
        issue.children.total
      }}
    </RouterLink>
    <RouterLink
      v-for="n in issue.open_blockers"
      :key="n"
      :to="selectIssue(route, n)"
      :aria-current-value="route.query.issue === n ? 'true' : 'false'"
      class="chip blocker"
      :tabindex="active ? 0 : -1"
      :aria-label="strings.blockedBy(n)"
      :title="strings.blockedBy(n)"
    >
      #{{ n }}
    </RouterLink>
    <span v-for="label in issue.labels" :key="label" class="chip label">{{
      label
    }}</span>
    <span v-if="issue.assignee" class="assignee" :title="issue.assignee.full">{{
      issue.assignee.short
    }}</span>
    <time :datetime="issue.updated_at" :title="absoluteTime(issue.updated_at)">
      {{ relativeTime(issue.updated_at, now) }}
    </time>
  </li>
</template>

<style scoped>
li {
  display: flex;
  align-items: baseline;
  gap: 0.55rem;
  flex-wrap: wrap;
  padding: 0.45rem var(--inset);
  border-bottom: 1px solid var(--line);
  overflow-wrap: anywhere;
}
li:hover {
  background: var(--hover);
}
li[aria-selected="true"] {
  background: var(--selected);
}
.issue-link {
  display: flex;
  flex: 1 1 12rem;
  gap: 0.8rem;
  align-items: baseline;
  min-width: 0;
  font-weight: 500;
}
.number {
  flex: none;
  min-width: 3ch;
  color: var(--muted);
  font:
    0.87rem ui-monospace,
    monospace;
}
.chip {
  border: 1px solid var(--line);
  border-radius: 4px;
  padding: 0 0.38rem;
  font-size: 0.85rem;
}
.children {
  font-variant-numeric: tabular-nums;
}
.blocker {
  color: light-dark(#944c3b, #e69883);
}
.label {
  border-radius: 1rem;
  background: var(--page);
}
.assignee,
time {
  color: var(--muted);
  font-size: 0.89rem;
}
time {
  flex: none;
  text-align: end;
  min-width: 3.6rem;
}
a:hover {
  color: var(--accent);
}
</style>
