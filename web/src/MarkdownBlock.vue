<script setup lang="ts">
import { useTemplateRef, watchEffect } from "vue";
import { useRoute, useRouter } from "vue-router";
import { selectIssue } from "./routes";

const props = defineProps<{ html: string }>();
const block = useTemplateRef<HTMLDivElement>("block");
const route = useRoute();
const router = useRouter();

watchEffect(() => {
  const element = block.value;
  if (!element) return;
  // Both bodies and comments arrive as comrak output sanitized by ammonia.
  element.innerHTML = props.html;
  for (const link of element.querySelectorAll<HTMLAnchorElement>("a[href]")) {
    const href = link.getAttribute("href") ?? "";
    const number = /^\?issue=(\d+)$/.exec(href)?.[1];
    if (number) {
      // Give copy-link and open-in-new-tab the same context as a plain click.
      link.href = router.resolve(selectIssue(route, number)).href;
    } else if (!/^\/p\/[^/]+\/\d+$/.test(href)) {
      continue;
    }
    link.dataset.issueLink = "";
  }
});

function follow(event: MouseEvent) {
  if (
    event.defaultPrevented ||
    event.button !== 0 ||
    event.metaKey ||
    event.ctrlKey ||
    event.shiftKey ||
    event.altKey
  )
    return;
  const link =
    event.target instanceof Element &&
    event.target.closest<HTMLAnchorElement>("a[data-issue-link]");
  if (link) {
    event.preventDefault();
    void router.push(link.pathname + link.search + link.hash);
  }
}
</script>

<template>
  <div ref="block" class="markdown" @click="follow" />
</template>

<style scoped>
.markdown {
  overflow-wrap: anywhere;
}
.markdown :deep(:first-child) {
  margin-block-start: 0;
}
.markdown :deep(:last-child) {
  margin-block-end: 0;
}
.markdown :deep(a) {
  color: var(--accent);
  text-decoration: underline;
  text-underline-offset: 0.14em;
}
.markdown :deep(pre),
.markdown :deep(code) {
  background: var(--page);
  border-radius: 4px;
}
.markdown :deep(code) {
  padding: 0.1em 0.25em;
}
.markdown :deep(pre) {
  overflow-x: auto;
  padding: 0.75rem;
}
.markdown :deep(img) {
  max-width: 100%;
  height: auto;
}
.markdown :deep(table) {
  display: block;
  overflow-x: auto;
  border-collapse: collapse;
}
.markdown :deep(th),
.markdown :deep(td) {
  border: 1px solid var(--line);
  padding: 0.3rem 0.65rem;
}
.markdown :deep(blockquote) {
  margin-inline: 0;
  border-inline-start: 3px solid var(--line);
  padding-inline-start: 0.8rem;
}
</style>
