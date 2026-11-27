<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch, watchEffect } from "vue";
import { useRoute, useRouter } from "vue-router";
import IssueRow from "./IssueRow.vue";
import IssuePanel from "./IssuePanel.vue";
import IssueState from "./IssueState.vue";
import ProjectSidebar from "./ProjectSidebar.vue";
import IssueFilters from "./IssueFilters.vue";
import { useLiveViews } from "./live-list";
import {
  listFilters,
  listUrl,
  panelUrl,
  parseRoute,
  projectPath,
  sidebarUrl,
  treePath,
} from "./routes";
import { strings } from "./strings";

const route = useRoute();
const router = useRouter();
const page = computed(() => parseRoute(route));
const filters = computed(() => listFilters(route.query));
const hideClosedKey = "birka.hideClosed";
function readHideClosed() {
  try {
    return localStorage.getItem(hideClosedKey) === "true";
  } catch {
    return false;
  }
}
const hideClosed = ref(readHideClosed());
watch(hideClosed, (hidden) => {
  try {
    localStorage.setItem(hideClosedKey, String(hidden));
  } catch {
    // The preference still works for this page when browser storage is disabled.
  }
});
const panelRequest = computed(() => panelUrl(page.value, route.query.issue));
const {
  sidebar,
  list: response,
  panel,
  missingProject,
  notice,
} = useLiveViews(
  computed(() => sidebarUrl(page.value)),
  computed(() => listUrl(page.value, filters.value, hideClosed.value)),
  panelRequest,
  computed(() => route.path),
);
const list = computed(() =>
  response.value?.kind === "groups" ? response.value : undefined,
);
const context = computed(() => list.value?.breadcrumbs.at(-1));
const panelOpen = computed(
  () => !!list.value?.project && route.query.issue !== undefined,
);

const heading = computed(
  () =>
    context.value?.title ??
    (page.value.kind === "loose" ? strings.loose : strings.all),
);
const emptyHint = computed(() => {
  if (
    filters.value.q ||
    filters.value.labels.length ||
    filters.value.assignee !== undefined ||
    hideClosed.value
  )
    return strings.noMatches;
  if (page.value.kind === "tree") return strings.emptyTree;
  return page.value.kind === "loose" ? strings.emptyLoose : strings.empty;
});

watchEffect(() => {
  if (page.value.kind === "home" && sidebar.value?.project) {
    void router.replace({
      path: projectPath(sidebar.value.project),
      query: route.query,
    });
  } else if (
    page.value.kind === "around" &&
    response.value?.kind === "location" &&
    response.value.project
  ) {
    const { project, parent } = response.value;
    void router.replace({
      path: parent ? treePath(project, parent) : projectPath(project),
      query: { ...route.query, issue: page.value.number },
    });
  }
});

const now = ref(Date.now());
let clock: number;
onMounted(() => {
  clock = window.setInterval(() => {
    now.value = Date.now();
  }, 60_000);
});
onUnmounted(() => {
  window.clearInterval(clock);
});
</script>

<template>
  <div class="workspace" :class="{ 'with-panel': panelOpen }">
    <ProjectSidebar :view="sidebar" />
    <main>
      <p v-if="notice" role="status" class="notice">{{ strings[notice] }}</p>
      <p v-if="missingProject" role="status" class="message">
        {{ strings.missing }}
      </p>
      <p
        v-else-if="
          page.kind === 'invalid' || response?.kind === 'missing_issue'
        "
        role="status"
        class="message"
      >
        {{ strings.missingIssue }}
      </p>
      <p v-else-if="sidebar?.project === null" class="message">
        {{ strings.noProject }}
      </p>
      <template v-else-if="list?.project">
        <nav class="breadcrumb" :aria-label="strings.breadcrumb">
          <RouterLink :to="projectPath(list.project)">{{
            list.project
          }}</RouterLink>
          <template
            v-for="crumb in list.breadcrumbs.slice(0, -1)"
            :key="crumb.number"
          >
            <span aria-hidden="true">/</span>
            <RouterLink :to="treePath(list.project, crumb.number)">{{
              crumb.title
            }}</RouterLink>
          </template>
          <span aria-hidden="true">/</span>
          <h1 aria-current="page">{{ heading }}</h1>
        </nav>
        <IssueFilters
          v-model:hide-closed="hideClosed"
          :filters="filters"
          :label-aliases="list.label_aliases"
          :former-assignee="list.former_assignee"
          :options="sidebar?.filters"
        />
        <div :key="route.path" class="groups">
          <details
            v-for="group in list.groups"
            :key="group.kind"
            :open="group.kind !== 'closed'"
            :aria-label="strings[group.kind]"
          >
            <summary>
              <IssueState :kind="group.kind" />{{ strings[group.kind] }}
              <span class="count">({{ group.issues.length }})</span>
            </summary>
            <ul>
              <IssueRow
                v-for="issue in group.issues"
                :key="issue.number"
                :issue="issue"
                :project="list.project"
                :now="now"
              />
            </ul>
          </details>
          <p v-if="!list.groups.length" class="message">
            {{ emptyHint }}
          </p>
          <RouterLink
            v-if="filters.q && page.kind !== 'all'"
            :to="{
              path: projectPath(list.project),
              query: { ...route.query, issue: undefined },
            }"
            class="expand-search"
          >
            {{ strings.searchProject }}
          </RouterLink>
        </div>
      </template>
      <p v-else-if="!notice" role="status" class="message">
        {{ strings.loading }}
      </p>
    </main>
    <IssuePanel
      v-if="panelOpen"
      :key="panelRequest"
      :view="panel"
      :invalid="!panelRequest"
      :now="now"
    />
  </div>
</template>

<style scoped>
.workspace {
  display: grid;
  grid-template-columns: clamp(15rem, 18vw, 20rem) minmax(0, 1fr);
  min-height: 100dvh;
}
@media (min-width: 921px) {
  .workspace.with-panel {
    grid-template-columns: clamp(15rem, 18vw, 20rem) minmax(0, 1fr) clamp(
        25rem,
        36vw,
        46rem
      );
  }
}
main {
  --inset: clamp(1rem, 2.5vw, 2.5rem);
  background: var(--surface);
  min-width: 0;
}
.breadcrumb {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 0.65rem;
  padding: 1.4rem var(--inset);
  border-bottom: 1px solid var(--line);
  overflow-wrap: anywhere;
}
.breadcrumb a,
.breadcrumb span {
  color: var(--muted);
}
.breadcrumb a:hover {
  color: var(--accent);
}
h1 {
  margin: 0;
  font-size: 1.15rem;
  font-weight: 650;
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
.message {
  padding: 1.2rem var(--inset);
  margin: 0;
  color: var(--muted);
}
.expand-search {
  display: inline-block;
  margin: 0.8rem var(--inset);
  color: var(--accent);
}
.expand-search:hover {
  text-decoration: underline;
}
.notice {
  margin: 0;
  padding: 0.65rem var(--inset);
  background: light-dark(#fff4d7, #39301e);
  color: light-dark(#6e4a09, #f7d48e);
}
@media (max-width: 640px) {
  .workspace {
    display: block;
  }
}
</style>
