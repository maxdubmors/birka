<script setup lang="ts">
import { useLiveList } from "./live-list";
import IssueState from "./IssueState.vue";
import { strings } from "./strings";

const props = defineProps<{ project?: string }>();
const { view, notice } = useLiveList(props.project);
</script>

<template>
  <p v-if="notice" role="status" class="notice">
    {{ strings[notice] }}
  </p>
  <div v-if="view?.project" class="project-heading">
    <span class="eyebrow">{{ strings.project }}</span>
    <h1>{{ view.project }}</h1>
  </div>
  <section v-if="view" :aria-label="strings.issues" class="issue-list">
    <h2>
      {{ strings.issues }} <span class="count">{{ view.issues.length }}</span>
    </h2>
    <table v-if="view.issues.length > 0">
      <thead>
        <tr>
          <th scope="col">
            {{ strings.number }}
          </th>
          <th scope="col">
            {{ strings.title }}
          </th>
          <th scope="col">
            {{ strings.state }}
          </th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="issue in view.issues" :key="issue.number">
          <td class="number">#{{ issue.number }}</td>
          <td class="issue-title">
            {{ issue.title }}
          </td>
          <td>
            <IssueState :state="issue.state" />
          </td>
        </tr>
      </tbody>
    </table>
    <p v-else class="empty">
      {{ view.project ? strings.empty : strings.noProject }}
    </p>
  </section>
  <p v-else-if="!notice" role="status">
    {{ strings.loading }}
  </p>
</template>

<style scoped>
.project-heading {
  margin-bottom: 1.8rem;
}
.eyebrow,
th {
  font-size: 0.85rem;
  font-weight: 550;
  color: var(--muted);
}
h1 {
  margin: 0.25rem 0 0;
  font-size: 2rem;
  line-height: 1.2;
  letter-spacing: -0.035em;
  overflow-wrap: anywhere;
}
.issue-list {
  background: var(--surface);
  border: 1px solid var(--line);
  border-radius: 9px;
  overflow: hidden;
}
h2 {
  display: flex;
  align-items: center;
  gap: 0.65rem;
  font-size: 1.12rem;
  margin: 0;
  padding: 1rem 1.2rem;
}
.count {
  color: var(--muted);
  font-size: 0.9rem;
  font-variant-numeric: tabular-nums;
  font-weight: 450;
}
table {
  width: 100%;
  border-collapse: collapse;
}
th,
td {
  padding: 0.6rem 1.2rem;
  border-top: 1px solid var(--line);
  text-align: left;
}
th {
  background: var(--page);
}
.number {
  width: 5rem;
  font:
    0.9rem ui-monospace,
    monospace;
  color: var(--muted);
}
.issue-title {
  overflow-wrap: anywhere;
}
td:last-child {
  width: 7rem;
}
.empty {
  padding: 1rem 1.2rem;
  border-top: 1px solid var(--line);
  margin: 0;
  color: var(--muted);
}
.notice {
  background: light-dark(#fff4d7, #39301e);
  color: light-dark(#6e4a09, #f7d48e);
  margin: 0 0 1.25rem;
  border-radius: 5px;
  padding: 0.65rem 1rem;
}
@media (max-width: 480px) {
  th,
  td {
    padding-inline: 0.65rem;
  }
}
</style>
