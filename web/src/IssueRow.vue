<script setup lang="ts">
import { computed } from "vue";
import { useRoute } from "vue-router";
import { actorText, actorTitle, type IssueRow } from "./list";
import { selectIssue, treePath } from "./routes";
import { shortcutTitle } from "./shortcuts";
import { strings } from "./strings";
import { absoluteTime, relativeTime } from "./time";

const props = defineProps<{
  issue: IssueRow;
  project: string;
  now: number;
  active: boolean;
}>();
const route = useRoute();
// A row is for scanning; the panel lists every Label.
const shownLabels = 3;
const labels = computed(() => {
  const all = props.issue.labels;
  // "+1" would take the room of the Label it hides.
  const cut = all.length > shownLabels + 1 ? shownLabels : all.length;
  const hidden = all.slice(cut);
  return {
    shown: all.slice(0, cut),
    hidden,
    more: "+" + String(hidden.length),
  };
});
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
      <span dir="auto">{{ issue.title }}</span>
    </RouterLink>
    <span class="meta">
      <RouterLink
        v-if="issue.children.total"
        :to="treePath(project, issue.number)"
        class="pill children"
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
        class="pill blocked"
        :tabindex="active ? 0 : -1"
        :aria-label="strings.blockedBy(n)"
        :title="strings.blockedBy(n)"
      >
        #{{ n }}
      </RouterLink>
      <span v-for="label in labels.shown" :key="label" class="pill">{{
        label
      }}</span>
      <span
        v-if="labels.hidden.length"
        class="pill"
        :title="labels.hidden.join(', ')"
      >
        {{ labels.more }}
      </span>
      <span
        v-if="issue.assignee"
        class="assignee"
        :title="actorTitle(issue.assignee)"
      >
        {{ actorText(issue.assignee) }}
      </span>
      <time
        :datetime="issue.updated_at"
        :title="absoluteTime(issue.updated_at)"
      >
        {{ relativeTime(issue.updated_at, now) }}
      </time>
    </span>
  </li>
</template>

<style scoped>
li {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  min-height: 40px;
  padding: 9px calc(var(--inset) - var(--rail));
  border-radius: 8px;
  overflow-wrap: anywhere;
}
li + li {
  margin-top: 2px;
}
li:hover {
  background: var(--hover);
}
/* A press on the title shows the fill the row takes once it opens. */
li[aria-selected="true"],
li:has(.issue-link:active) {
  background: var(--selected);
}
li[aria-selected="true"] {
  box-shadow: inset 0 0 0 1px var(--edge);
}
/* Neutral pills share their fill with the selected row. */
li[aria-selected="true"] .pill:not(.blocked) {
  --tone-bg: var(--surface);
}
/* The title takes its own width, so metadata that does not fit beside it
   wraps below as one block instead of squeezing the title. */
.issue-link {
  display: flex;
  flex: 1 1 auto;
  gap: 12px;
  align-items: baseline;
  min-width: 0;
  font-weight: 500;
}
.meta {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  align-items: center;
  gap: 8px;
  max-width: 100%;
  margin-inline-start: auto;
}
.number {
  flex: none;
  /* IssueList sets the width of its longest number, so titles line up. */
  min-width: var(--number-width, 3ch);
  color: var(--muted);
  font: var(--text-meta) var(--font-mono);
}
.children {
  font-variant-numeric: tabular-nums;
}
.assignee,
time {
  color: var(--muted);
  font-size: var(--text-meta);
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
