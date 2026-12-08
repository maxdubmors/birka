<script setup lang="ts">
import {
  computed,
  onMounted,
  onUnmounted,
  ref,
  shallowRef,
  useTemplateRef,
  watch,
  watchEffect,
  watchSyncEffect,
} from "vue";
import { useRoute, useRouter } from "vue-router";
import IssueList from "./IssueList.vue";
import IssuePanel from "./IssuePanel.vue";
import ProjectSidebar from "./ProjectSidebar.vue";
import IssueFilters from "./IssueFilters.vue";
import ShortcutHelp from "./ShortcutHelp.vue";
import { createShortcutRegistry } from "./shortcuts";
import { useLiveViews } from "./live-list";
import {
  isFiltered,
  listFilters,
  listUrl,
  panelUrl,
  parseRoute,
  projectPath,
  selectIssue,
  sidebarUrl,
  treePath,
} from "./routes";
import { strings } from "./strings";
import type { PanelResponse } from "./panel";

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
// The panel stays while its list reloads, such as on the way to another
// Project, and keeps showing its last Issue while it slides away once closed.
const panelWanted = computed(
  () =>
    route.query.issue !== undefined &&
    !missingProject.value &&
    (response.value === undefined ||
      response.value.kind === "location" ||
      !!list.value?.project),
);
const panelMounted = ref(false);
const shownPanel = shallowRef<{ request?: string; view?: PanelResponse }>({});
watchSyncEffect(() => {
  if (!panelOpen.value) return;
  panelMounted.value = true;
  shownPanel.value = { request: panelRequest.value, view: panel.value };
});
const issueList = useTemplateRef("issueList");
const issueFilters = useTemplateRef("issueFilters");
const help = useTemplateRef("help");

let focusPath: string | undefined;
function visitList(path: string) {
  focusPath = path;
  void router.push(path);
}
// Changing context remounts the list after its snapshot arrives.
watch(
  issueList,
  (view) => {
    if (!view) return;
    if (focusPath === route.path && document.activeElement === document.body)
      view.focus();
    focusPath = undefined;
  },
  { flush: "post" },
);

function openChildren() {
  const project = page.value.project;
  const row = issueList.value?.active;
  const detail = panel.value?.issue;
  const parent = detail ?? row;
  const progress = detail?.progress ?? row?.children;
  if (project && parent && progress?.total)
    visitList(treePath(project, parent.number));
}

function parentList() {
  const current = page.value;
  if (current.kind !== "tree" && current.kind !== "loose") return;
  const parent = list.value?.breadcrumbs.at(-2);
  visitList(
    parent
      ? treePath(current.project, parent.number)
      : projectPath(current.project),
  );
}

const keyboard = createShortcutRegistry();
// A key can arrive before Vue flushes the route change that opened the panel.
watchSyncEffect(() => {
  keyboard.setActive("panel", panelOpen.value);
});

function keydown(event: KeyboardEvent) {
  const target = event.target;
  if (!(target instanceof Element)) return;
  if (
    target.closest(
      'textarea, select, [contenteditable], [role="menu"], input:not([type="search"], [type="checkbox"])',
    )
  )
    return;
  if (event.key === "Enter" && target.closest("a, button, input, summary"))
    return;
  const command = keyboard.commandFor(event);
  if (!command || !issueList.value || !issueFilters.value || !help.value)
    return;
  event.preventDefault();
  command.run({
    list: issueList.value,
    search: issueFilters.value,
    help: help.value,
    openChildren,
    parentList,
    closePanel() {
      void router.push(selectIssue(route));
    },
  });
}

// A deep tree shows the Project, "…" and the parent until "…" is pressed.
const pathExpanded = ref(false);
watch(
  () => route.path,
  () => {
    pathExpanded.value = false;
  },
);
const crumbs = computed(() => {
  const ancestors = list.value?.breadcrumbs.slice(0, -1) ?? [];
  if (pathExpanded.value || ancestors.length <= 2)
    return { hidden: false, shown: ancestors };
  return { hidden: true, shown: ancestors.slice(-1) };
});

const heading = computed(
  () =>
    context.value?.title ??
    (page.value.kind === "loose" ? strings.loose : strings.all),
);
const emptyHint = computed(() => {
  if (isFiltered(filters.value) || hideClosed.value) return strings.noMatches;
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
  window.addEventListener("keydown", keydown);
  clock = window.setInterval(() => {
    now.value = Date.now();
  }, 60_000);
});
onUnmounted(() => {
  window.removeEventListener("keydown", keydown);
  window.clearInterval(clock);
});
</script>

<template>
  <div class="workspace" :class="{ 'with-panel': panelMounted }">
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
        <header class="heading">
          <nav class="breadcrumb" :aria-label="strings.breadcrumb">
            <span class="crumb">
              <RouterLink :to="projectPath(list.project)">{{
                list.project
              }}</RouterLink>
              <span v-if="list.archived" class="archive-label" lang="ru">{{
                strings.archived
              }}</span>
            </span>
            <span v-if="crumbs.hidden" class="crumb">
              <button
                type="button"
                class="more"
                :aria-label="strings.showPath"
                :title="strings.showPath"
                @click="pathExpanded = true"
              >
                …
              </button>
            </span>
            <span
              v-for="crumb in crumbs.shown"
              :key="crumb.number"
              class="crumb"
            >
              <RouterLink :to="treePath(list.project, crumb.number)">
                <bdi>{{ crumb.title }}</bdi>
              </RouterLink>
            </span>
            <h1 aria-current="page" dir="auto">{{ heading }}</h1>
          </nav>
          <ShortcutHelp
            ref="help"
            @toggle="keyboard.setActive('help', $event)"
          />
        </header>
        <IssueFilters
          ref="issueFilters"
          v-model:hide-closed="hideClosed"
          :filters="filters"
          :label-aliases="list.label_aliases"
          :former-assignee="list.former_assignee"
          :options="list.filter_options"
          @search-focus="keyboard.setActive('search', $event)"
        />
        <IssueList
          ref="issueList"
          :key="route.path"
          :groups="list.groups"
          :project="list.project"
          :now="now"
        />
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
      </template>
      <p v-else-if="!notice" role="status" class="message">
        {{ strings.loading }}
      </p>
    </main>
    <IssuePanel
      v-if="panelMounted"
      :view="shownPanel.view"
      :request="shownPanel.request"
      :leaving="!panelWanted"
      :now="now"
      @gone="panelMounted = false"
    />
  </div>
</template>

<style scoped>
/* The sidebar lies on the canvas; the list and the panel are surfaces a --frame apart and from the edges. */
.workspace {
  display: grid;
  grid-template-columns: clamp(15rem, 18vw, 20rem) minmax(0, 1fr);
  gap: var(--frame);
  min-height: 100dvh;
  padding: var(--frame);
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
  /* Text column of the header and the rows; the rows' fills reach --rail from the edge. */
  --inset: 22px;
  --rail: 8px;
  min-width: 0;
  min-height: calc(100dvh - 2 * var(--frame));
  padding-bottom: 8px;
  border-radius: 10px;
  background: var(--surface);
  overflow: clip;
}
/* The help button keeps its corner however the path wraps. */
.heading {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 20px var(--inset) 6px;
}
.breadcrumb {
  display: flex;
  flex: 1;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 4px 0;
  min-width: 0;
  overflow-wrap: anywhere;
}
/* The separator follows the crumb's last character without a space, so it
   never starts a line of its own. */
.crumb {
  min-width: 0;
  color: var(--muted);
}
.crumb::after {
  content: "/" / "";
  margin-inline: 8px;
}
.breadcrumb a {
  transition: color 0.12s;
}
.breadcrumb a:hover,
.more:hover {
  color: var(--accent);
}
.more {
  padding: 0 2px;
  border: 0;
  background: none;
  color: inherit;
  font: inherit;
  cursor: pointer;
}
h1 {
  margin: 0;
  font: 600 22px/1.2 var(--font-serif);
  letter-spacing: -0.015em;
}
.message {
  padding: 16px var(--inset);
  margin: 0;
  color: var(--muted);
}
.expand-search {
  display: inline-block;
  margin: 12px var(--inset);
  color: var(--accent);
}
.expand-search:hover {
  text-decoration: underline;
}
.notice {
  margin: 0;
  padding: 10px var(--inset);
  background: light-dark(#fff4d7, #39301e);
  color: light-dark(#6e4a09, #f7d48e);
}
@media (max-width: 640px) {
  .workspace {
    display: flex;
    flex-direction: column;
  }
  main {
    min-height: auto;
  }
}
@media (max-width: 560px) {
  main {
    --inset: 12px;
    --rail: 4px;
  }
}
</style>
