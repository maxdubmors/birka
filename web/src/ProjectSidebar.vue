<script setup lang="ts">
import icon from "../../assets/icon.svg";
import type { Sidebar } from "./list";
import { projectPath, selectIssue, treePath } from "./routes";
import { strings } from "./strings";

defineProps<{ view?: Sidebar }>();
</script>

<template>
  <aside>
    <div class="brand">
      <img :src="icon" alt="" width="24" height="24" />{{ strings.brand }}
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
          <RouterLink :to="projectPath(view.project) + '/loose'">{{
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
  top: 0;
  height: 100dvh;
  overflow: auto;
  padding: 0 0.85rem 1.5rem;
  background: var(--page);
  border-right: 1px solid var(--line);
}
.brand {
  display: flex;
  align-items: center;
  gap: 0.6rem;
  height: 4.25rem;
  padding-inline: 0.65rem;
  font-size: 1.35rem;
  font-weight: 700;
  letter-spacing: -0.04em;
}
nav {
  margin-top: 1.25rem;
}
h2 {
  margin: 0 0 0.3rem;
  padding: 0 0.65rem;
  color: var(--muted);
  font-size: 0.85rem;
  font-weight: 600;
}
a {
  display: block;
  padding: 0.38rem 0.65rem;
  border-radius: 5px;
  overflow-wrap: anywhere;
}
a:hover {
  background: var(--hover);
}
a:not(.project, .working).router-link-exact-active,
.selected {
  background: var(--selected);
  color: var(--accent);
}
.project {
  display: flex;
  align-items: center;
  gap: 0.55rem;
}
.project.current {
  font-weight: 650;
}
.project-mark {
  width: 0.65rem;
  height: 0.65rem;
  border: 1px solid var(--muted);
  border-radius: 3px;
  flex: none;
}
.current .project-mark {
  background: var(--accent);
  border-color: var(--accent);
}
.working small {
  display: block;
  color: var(--muted);
}
@media (max-width: 640px) {
  aside {
    position: static;
    height: auto;
    max-height: 38dvh;
    border-right: 0;
    border-bottom: 1px solid var(--line);
    padding-block: 0.5rem;
  }
  .brand {
    height: 2.5rem;
  }
  nav {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    margin-top: 0.3rem;
  }
  .working small {
    display: inline;
    margin-left: 0.4rem;
  }
}
</style>
