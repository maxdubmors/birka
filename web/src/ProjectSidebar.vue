<script setup lang="ts">
import type { Sidebar } from "./list";
import { loosePath, projectPath, selectIssue, treePath } from "./routes";
import { strings } from "./strings";

defineProps<{ view?: Sidebar }>();
</script>

<template>
  <aside>
    <div class="brand">
      <!-- The mark of assets/icon.svg in the text color, so it suits both themes. -->
      <svg class="mark" aria-hidden="true" viewBox="0 0 64 64">
        <rect width="64" height="64" rx="14" />
        <text x="32" y="32" dy="0.35em" text-anchor="middle">B</text>
      </svg>
      {{ strings.brand }}
    </div>
    <template v-if="view">
      <nav :aria-label="strings.projects">
        <h2>{{ strings.projects }}</h2>
        <RouterLink
          v-for="name in view.projects"
          :key="name"
          :to="projectPath(name)"
          class="project"
          :class="{ current: name === view.project }"
        >
          <span class="project-mark" aria-hidden="true" />{{ name }}
        </RouterLink>
      </nav>
      <template v-if="view.project">
        <nav :aria-label="strings.trees">
          <h2>{{ strings.trees }}</h2>
          <RouterLink
            v-for="tree in view.trees"
            :key="tree.number"
            :to="treePath(view.project, tree.number)"
          >
            {{ tree.title }}
          </RouterLink>
        </nav>
        <nav :aria-label="strings.views">
          <RouterLink :to="projectPath(view.project)">{{
            strings.all
          }}</RouterLink>
          <RouterLink :to="loosePath(view.project)">{{
            strings.loose
          }}</RouterLink>
        </nav>
        <nav :aria-label="strings.working">
          <h2>{{ strings.working }}</h2>
          <RouterLink
            v-for="issue in view.working"
            :key="issue.number"
            :to="selectIssue($route, issue.number)"
            :aria-current-value="
              $route.query.issue === issue.number ? 'true' : 'false'
            "
            class="working"
            :class="{ selected: $route.query.issue === issue.number }"
          >
            <span>{{ issue.title }}</span>
            <small :title="issue.assignee.full">{{
              issue.assignee.short
            }}</small>
          </RouterLink>
        </nav>
      </template>
    </template>
  </aside>
</template>

<style scoped>
aside {
  position: sticky;
  top: var(--frame);
  height: calc(100dvh - 2 * var(--frame));
  overflow: auto;
  padding: 0 4px 16px;
}
.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  height: 52px;
  padding-inline: 10px;
  font-size: 17px;
  font-weight: 650;
  letter-spacing: -0.02em;
}
.mark {
  width: 22px;
  height: 22px;
  flex: none;
}
.mark rect {
  fill: currentColor;
}
.mark text {
  fill: var(--surface);
  font-size: 32px;
  font-weight: 600;
}
nav {
  margin-top: 20px;
}
h2 {
  margin: 0 0 4px;
  padding: 0 10px;
  color: var(--muted);
  font-size: 12px;
  font-weight: 600;
}
a {
  display: block;
  padding: 6px 10px;
  border-radius: 8px;
  overflow-wrap: anywhere;
  transition: background 0.12s;
}
a:hover {
  background: var(--chrome-hover);
}
a:not(.project, .working).router-link-exact-active,
.selected {
  background: var(--surface);
  box-shadow: var(--shadow);
}
.project {
  display: flex;
  align-items: center;
  gap: 8px;
}
.project.current {
  font-weight: 650;
}
.project-mark {
  width: 8px;
  height: 8px;
  border: 1px solid var(--muted);
  border-radius: 999px;
  flex: none;
}
.current .project-mark {
  background: var(--accent);
  border-color: var(--accent);
}
.working small {
  display: block;
  color: var(--muted);
  font-size: 12px;
}
@media (max-width: 640px) {
  aside {
    position: static;
    height: auto;
    max-height: 38dvh;
    padding-block: 4px;
  }
  .brand {
    height: 36px;
  }
  nav {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    margin-top: 4px;
  }
  .working small {
    display: inline;
    margin-left: 6px;
  }
}
</style>
