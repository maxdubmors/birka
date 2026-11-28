<script setup lang="ts">
import { computed } from "vue";
import { useRoute } from "vue-router";
import MarkdownBlock from "./MarkdownBlock.vue";
import type { PanelResponse } from "./panel";
import { selectIssue } from "./routes";
import { shortcutTitle } from "./shortcuts";
import { activityText, strings } from "./strings";
import { absoluteTime, relativeTime } from "./time";

const props = defineProps<{
  view?: PanelResponse;
  invalid: boolean;
  now: number;
}>();
const issue = computed(() => props.view?.issue);
const route = useRoute();
const relations = [
  { field: "blocked_by", heading: strings.blockedByHeading },
  { field: "blocks", heading: strings.blocks },
] as const;
</script>

<template>
  <aside :aria-label="strings.panel" class="panel">
    <header>
      <span v-if="issue" class="number">#{{ issue.number }}</span>
      <RouterLink
        class="close"
        :to="selectIssue(route)"
        :aria-label="strings.closePanel"
        :title="shortcutTitle('closePanel')"
      >
        ×
      </RouterLink>
    </header>
    <template v-if="issue">
      <h2>{{ issue.title }}</h2>
      <dl>
        <dt>{{ strings.status }}</dt>
        <dd>
          {{
            issue.close_reason
              ? strings.closed + " · " + strings[issue.close_reason]
              : strings[issue.state]
          }}
        </dd>
        <dt>{{ strings.assignee }}</dt>
        <dd :title="issue.assignee?.full">
          {{ issue.assignee?.short ?? strings.unassigned }}
        </dd>
        <template v-if="issue.labels.length">
          <dt>{{ strings.labels }}</dt>
          <dd class="labels">
            <span v-for="label in issue.labels" :key="label">{{ label }}</span>
          </dd>
        </template>
        <dt>{{ strings.author }}</dt>
        <dd>{{ issue.author }}</dd>
        <dt>{{ strings.revision }}</dt>
        <dd>{{ issue.revision }}</dd>
      </dl>

      <MarkdownBlock
        v-if="issue.body_html"
        class="body"
        :html="issue.body_html"
      />
      <section
        v-if="issue.children.length"
        :aria-label="strings.childrenHeading"
      >
        <h3>
          {{ strings.childrenHeading }}
          <span class="count">
            {{ issue.progress.closed }}/{{ issue.progress.total }}
          </span>
        </h3>
        <ul>
          <li v-for="child in issue.children" :key="child.number">
            <RouterLink
              :to="selectIssue(route, child.number)"
              :class="{ closed: child.state === 'closed' }"
            >
              <span class="number">#{{ child.number }}</span> {{ child.title }}
            </RouterLink>
            <span
              v-if="child.progress.total"
              class="count"
              :title="
                strings.children(
                  child.title,
                  child.progress.closed,
                  child.progress.total,
                )
              "
            >
              {{ child.progress.closed }}/{{ child.progress.total }}
            </span>
            <span v-if="child.frontier" class="frontier">{{
              strings.frontier
            }}</span>
          </li>
        </ul>
      </section>
      <template v-for="{ field, heading } in relations" :key="field">
        <section v-if="issue[field].length" :aria-label="heading">
          <h3>{{ heading }}</h3>
          <ul>
            <li v-for="related in issue[field]" :key="related.number">
              <RouterLink
                :to="selectIssue(route, related.number)"
                :class="{ closed: related.state === 'closed' }"
              >
                <span class="number">#{{ related.number }}</span>
                {{ related.title }}
              </RouterLink>
            </li>
          </ul>
        </section>
      </template>
      <section
        v-if="issue.external_refs.length"
        :aria-label="strings.externalRefs"
      >
        <h3>{{ strings.externalRefs }}</h3>
        <ul>
          <li v-for="reference in issue.external_refs" :key="reference.label">
            <a
              v-if="reference.href"
              :href="reference.href"
              :title="reference.href"
              rel="noreferrer"
            >
              {{ reference.label }}
            </a>
            <span v-else>{{ reference.label }}</span>
          </li>
        </ul>
      </section>
      <section :aria-label="strings.activity">
        <h3>{{ strings.activity }}</h3>
        <ol>
          <li v-for="event in issue.activity" :key="event.seq" class="event">
            <div class="byline">
              <b :title="event.actor.full">{{ event.actor.short }}</b>
              <time :datetime="event.at" :title="absoluteTime(event.at)">{{
                relativeTime(event.at, now)
              }}</time>
            </div>
            <div class="change">{{ activityText(event) }}</div>
            <MarkdownBlock
              v-if="event.kind === 'comment'"
              class="comment"
              :html="event.html"
            />
          </li>
        </ol>
      </section>
    </template>
    <p v-else role="status">
      {{ invalid || view ? strings.missingIssue : strings.loading }}
    </p>
  </aside>
</template>

<style scoped>
.panel {
  position: sticky;
  top: 0;
  height: 100dvh;
  overflow: auto;
  overscroll-behavior: contain;
  overflow-wrap: anywhere;
  padding: 1rem clamp(1.15rem, 2vw, 2rem) 2rem;
  border-inline-start: 1px solid var(--line);
  background: var(--surface);
}
header,
.byline,
.labels,
li {
  display: flex;
  align-items: baseline;
  gap: 0.55rem;
}
header {
  align-items: center;
}
.close {
  margin-inline-start: auto;
  display: grid;
  place-items: center;
  font-size: 1.5rem;
  height: 2rem;
  width: 2rem;
  border-radius: 4px;
}
.close:hover {
  background: var(--hover);
}
h2 {
  font-size: 1.45rem;
  line-height: 1.3;
  margin: 0.4rem 0 1.25rem;
}
h3 {
  font-size: 1rem;
  margin: 0 0 0.55rem;
}
dl {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  align-items: baseline;
  gap: 0.4rem 1.25rem;
  margin: 0;
}
dd {
  margin: 0;
}
dt,
time,
.number,
.count,
.change,
.close {
  color: var(--muted);
}
.number,
.count {
  font-variant-numeric: tabular-nums;
}
.count {
  font-weight: 450;
}
.labels,
li,
.byline {
  flex-wrap: wrap;
}
.labels span,
.frontier {
  border: 1px solid var(--line);
  border-radius: 1rem;
  padding: 0 0.5rem;
  font-size: 0.85rem;
}
.frontier {
  color: var(--accent);
}
section,
.body {
  margin-top: 1.3rem;
  border-top: 1px solid var(--line);
  padding-top: 1rem;
}
ul,
ol {
  list-style: none;
  padding: 0;
  margin: 0;
}
li + li {
  margin-top: 0.35rem;
}
section a:hover {
  color: var(--accent);
  text-decoration: underline;
}
.closed {
  text-decoration: line-through;
  color: var(--muted);
}
.event {
  display: block;
  padding: 0.5rem 0;
}
.event + .event {
  border-top: 1px solid var(--line);
}
.byline time {
  margin-inline-start: auto;
  font-size: 0.85rem;
}
.comment {
  margin-top: 0.45rem;
}
@media (max-width: 920px) {
  .panel {
    position: fixed;
    inset: 0 0 0 auto;
    width: min(36rem, 100%);
    z-index: 1;
    box-shadow: -4px 0 16px #0001;
  }
}
</style>
