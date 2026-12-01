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
  // A missing image leaves its alt text instead of the broken-image icon.
  for (const image of element.querySelectorAll("img")) {
    const replace = () => {
      const alt = document.createElement("span");
      alt.className = "missing-image";
      alt.textContent = image.alt;
      if (image.alt) image.replaceWith(alt);
      else image.remove();
    };
    if (image.complete && !image.naturalWidth) replace();
    else image.addEventListener("error", replace, { once: true });
  }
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
  text-decoration-color: color-mix(in srgb, var(--accent) 45%, transparent);
  text-underline-offset: 0.14em;
}
.markdown :deep(pre),
.markdown :deep(code) {
  background: var(--chrome);
  border-radius: 6px;
  font-family: var(--font-mono);
}
.markdown :deep(code) {
  padding: 0.1em 0.3em;
  font-size: 0.87em;
}
.markdown :deep(pre) {
  overflow-x: auto;
  padding: 12px;
  border-radius: 8px;
}
.markdown :deep(pre code) {
  padding: 0;
  background: none;
  font-size: 0.87em;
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
/* Cells break between words, never inside one: the table scrolls instead. */
.markdown :deep(th),
.markdown :deep(td) {
  border: 1px solid var(--line);
  padding: 4px 10px;
  overflow-wrap: normal;
}
.markdown :deep(.missing-image) {
  display: inline-block;
  padding: 2px 8px;
  border: 1px dashed var(--line);
  border-radius: 6px;
  color: var(--muted);
  font-size: var(--text-meta);
}
.markdown :deep(blockquote) {
  margin-inline: 0;
  border-inline-start: 3px solid var(--line);
  padding-inline-start: 12px;
}
</style>
