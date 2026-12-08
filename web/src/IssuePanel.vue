<script setup lang="ts">
import { computed, useTemplateRef, watch } from "vue";
import { useRoute } from "vue-router";
import MarkdownBlock from "./MarkdownBlock.vue";
import { actorText, actorTitle } from "./list";
import type { PanelResponse } from "./panel";
import { selectIssue } from "./routes";
import { shortcutTitle } from "./shortcuts";
import { activityText, strings } from "./strings";
import { absoluteTime, relativeTime } from "./time";

const props = defineProps<{
  view?: PanelResponse;
  /** The panel's API request; another Issue replaces the content, not the panel. */
  request?: string;
  /** Closed: the panel plays its exit transition, then emits gone. */
  leaving: boolean;
  now: number;
}>();
const emit = defineEmits<{ gone: [] }>();
const panel = useTemplateRef("panel");
const issue = computed(() => props.view?.issue);

watch(
  () => props.request,
  () => {
    panel.value?.scrollTo({ top: 0 });
  },
  { flush: "post" },
);
// A panel without an exit transition, as in the wide layout, goes at once.
// Reopening reverses the transition, which cancels the wait.
watch(
  () => props.leaving,
  async (leaving) => {
    const element = panel.value;
    if (!leaving || !element) return;
    try {
      await Promise.all(
        element
          .getAnimations()
          .filter((running) => running instanceof CSSTransition)
          .map((running) => running.finished),
      );
    } catch {
      return;
    }
    if (props.leaving) emit("gone");
  },
  { flush: "post" },
);
const route = useRoute();
// Open children come first; the closed ones of a large tree fold away.
const childParts = computed(() => {
  const all = issue.value?.children ?? [];
  return [
    { folded: false, children: all.filter((c) => c.state === "open") },
    { folded: true, children: all.filter((c) => c.state === "closed") },
  ].filter((part) => part.children.length);
});
const relations = [
  { field: "blocked_by", heading: strings.blockedByHeading },
  { field: "blocks", heading: strings.blocks },
] as const;
</script>

<template>
  <aside
    ref="panel"
    :aria-label="strings.panel"
    class="panel"
    :class="{ leaving }"
    :inert="leaving"
  >
    <div :key="request">
      <header>
        <span v-if="issue" class="number">#{{ issue.number }}</span>
        <span v-if="view?.archived" class="archive-label" lang="ru">{{
          strings.archived
        }}</span>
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
        <h2 dir="auto">{{ issue.title }}</h2>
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
          <dd :title="issue.assignee ? actorTitle(issue.assignee) : undefined">
            {{
              issue.assignee ? actorText(issue.assignee) : strings.unassigned
            }}
          </dd>
          <template v-if="issue.labels.length">
            <dt>{{ strings.labels }}</dt>
            <dd class="labels">
              <span v-for="label in issue.labels" :key="label" class="pill">{{
                label
              }}</span>
            </dd>
          </template>
          <dt>{{ strings.author }}</dt>
          <dd :title="actorTitle(issue.author)">
            {{ actorText(issue.author) }}
          </dd>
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
          <component
            :is="part.folded ? 'details' : 'div'"
            v-for="part in childParts"
            :key="String(part.folded)"
            :class="{ 'closed-children': part.folded }"
          >
            <summary v-if="part.folded">
              {{ strings.closed }}
              <span class="count">{{ part.children.length }}</span>
            </summary>
            <ul>
              <li v-for="child in part.children" :key="child.number">
                <RouterLink
                  :to="selectIssue(route, child.number)"
                  :class="{ closed: child.state === 'closed' }"
                >
                  <span class="number">#{{ child.number }}</span>
                  <bdi>{{ child.title }}</bdi>
                </RouterLink>
                <span
                  v-if="child.progress.total"
                  class="pill count"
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
                <span v-if="child.frontier" class="pill">{{
                  strings.frontier
                }}</span>
              </li>
            </ul>
          </component>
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
                  <bdi>{{ related.title }}</bdi>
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
                <b :title="actorTitle(event.actor)">{{
                  actorText(event.actor)
                }}</b>
                <time :datetime="event.at" :title="absoluteTime(event.at)">{{
                  relativeTime(event.at, now)
                }}</time>
              </div>
              <div
                class="change"
                :title="
                  event.kind === 'assigned' && event.assignee
                    ? actorTitle(event.assignee)
                    : undefined
                "
              >
                {{ activityText(event) }}
              </div>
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
        {{ !request || view ? strings.missingIssue : strings.loading }}
      </p>
    </div>
  </aside>
</template>

<style scoped>
.panel {
  position: sticky;
  top: var(--frame);
  height: calc(100dvh - 2 * var(--frame));
  overflow: auto;
  overscroll-behavior: contain;
  overflow-wrap: anywhere;
  padding: 18px 24px 32px;
  border-radius: 10px;
  background: var(--surface);
}
header,
.byline,
.labels,
li {
  display: flex;
  align-items: baseline;
  gap: 8px;
}
header {
  align-items: center;
}
@media (min-width: 921px) {
  header .archive-label {
    display: none;
  }
}
.close {
  margin-inline-start: auto;
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: 8px;
  background: var(--chrome);
  font-size: 20px;
  box-shadow: inset 0 0 0 1px var(--edge);
  transition:
    background 0.12s,
    color 0.12s,
    transform 0.12s;
}
.close:hover {
  background: var(--chrome-hover);
  color: var(--ink);
}
.close:active {
  background: var(--chrome-press);
  transform: scale(var(--press-scale));
  transition-duration: 0s;
}
h2 {
  margin: 8px 0 18px;
  font: 600 22px/1.25 var(--font-serif);
  letter-spacing: -0.015em;
}
h3 {
  margin: 0 0 8px;
  font-size: 13px;
  font-weight: 600;
}
dl {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  align-items: baseline;
  gap: 8px 20px;
  margin: 0;
  font-size: 13px;
}
dt {
  font-size: var(--text-meta);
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
.number {
  font: var(--text-meta) var(--font-mono);
}
/* Separates a related Issue's number from its isolated title. */
section a .number {
  margin-inline-end: 0.4em;
}
.count {
  font-variant-numeric: tabular-nums;
  font-weight: 450;
}
.labels,
li,
.byline {
  flex-wrap: wrap;
}
.labels {
  align-items: center;
  gap: 6px;
}
section,
.body {
  margin-top: 22px;
  padding-top: 18px;
  border-top: 1px solid var(--hair);
}
.body {
  font-size: 15px;
  line-height: 1.6;
}
ul,
ol {
  list-style: none;
  padding: 0;
  margin: 0;
}
li + li {
  margin-top: 6px;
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
  padding: 10px 0;
}
.event + .event {
  margin-top: 0;
  border-top: 1px solid var(--hair);
}
.byline time {
  margin-inline-start: auto;
  font-size: 12px;
}
.change {
  font-size: 13px;
}
.comment {
  margin-top: 6px;
}
.closed-children {
  margin-top: 6px;
}
.closed-children summary {
  color: var(--muted);
  font-size: var(--text-meta);
  cursor: pointer;
}
.closed-children > ul {
  margin-top: 6px;
}
/* Over the list the panel is a raised surface that enters from the right edge
   it is pinned to and leaves the same way. A transition reverses from where it
   is, so reopening mid-exit turns the panel back. */
@media (max-width: 920px) {
  .panel {
    --offscreen: translateX(calc(100% + var(--frame) + 48px));
    --hair: var(--hair-raised);
    position: fixed;
    inset: var(--frame) var(--frame) var(--frame) auto;
    z-index: 1;
    width: min(36rem, calc(100% - 2 * var(--frame)));
    height: auto;
    background: var(--surface-raised);
    box-shadow: var(--shadow-overlay);
    transition: transform 0.32s cubic-bezier(0.32, 0.72, 0, 1);
  }
  .panel.leaving {
    transform: var(--offscreen);
  }
  @starting-style {
    .panel {
      transform: var(--offscreen);
    }
  }
}
@media (max-width: 920px) and (prefers-reduced-motion: reduce) {
  .panel {
    transition: opacity 0.2s ease-out;
  }
  .panel.leaving {
    transform: none;
    opacity: 0;
  }
  @starting-style {
    .panel {
      transform: none;
      opacity: 0;
    }
  }
}
</style>
