import { computed, onMounted, onUnmounted, ref, shallowRef } from "vue";
import { createListLoader, type IssueList } from "./list";

export function useLiveList(project?: string) {
  const view = shallowRef<IssueList>();
  const missing = ref(false);
  const loadFailed = ref(false);
  const connection = ref<"offline" | "schemaChanged" | null>(null);
  const notice = computed(
    () =>
      connection.value ??
      (loadFailed.value ? "loadFailed" : missing.value ? "missing" : null),
  );
  const load = createListLoader(project, (next, notFound) => {
    view.value = notFound ? undefined : next;
    missing.value = notFound;
  });
  const controller = new AbortController();
  let source: EventSource;
  let offlineTimer: number | undefined;
  let retryTimer: number | undefined;

  function disconnected() {
    if (controller.signal.aborted) return;
    offlineTimer ??= window.setTimeout(() => {
      connection.value = "offline";
    }, 2000);
  }

  async function refresh() {
    window.clearTimeout(retryTimer);
    try {
      await load(controller.signal);
      loadFailed.value = false;
    } catch {
      if (controller.signal.aborted) return;
      loadFailed.value = true;
      window.clearTimeout(retryTimer);
      retryTimer = window.setTimeout(() => {
        void refresh();
      }, 1000);
    }
  }

  function stop() {
    source.close();
    controller.abort();
    window.clearTimeout(offlineTimer);
    window.clearTimeout(retryTimer);
  }
  onMounted(() => {
    source = new EventSource("/api/events");
    source.onopen = () => {
      window.clearTimeout(offlineTimer);
      offlineTimer = undefined;
      connection.value = null;
    };
    // Every connection starts with the current cursor, even on a reconnect
    // where the event log did not advance. Revalidate the visible list then too.
    source.onmessage = () => {
      void refresh();
    };
    source.onerror = disconnected;
    source.addEventListener("schema_changed", () => {
      stop();
      connection.value = "schemaChanged";
    });
    disconnected();
  });
  onUnmounted(stop);
  return { view, notice };
}
