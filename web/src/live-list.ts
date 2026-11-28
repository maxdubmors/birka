import {
  computed,
  onMounted,
  onUnmounted,
  ref,
  shallowRef,
  watch,
  type Ref,
} from "vue";
import {
  createViewLoader,
  type Snapshot,
  type ListResponse,
  type Sidebar,
} from "./list";
import type { PanelResponse } from "./panel";

function useRegion<T extends Snapshot>(
  url: Readonly<Ref<string | undefined>>,
  updates: Ref<number>,
  stopped: Readonly<Ref<boolean>>,
  context = url,
) {
  const view = shallowRef<T>();
  const missing = ref(false);
  const failed = ref(false);
  watch(
    [url, stopped, context],
    ([url, stopped, context], [previousUrl, , previousContext], cleanup) => {
      // A terminal event freezes the current view. It cannot serve another URL.
      if (stopped && url === previousUrl) return;
      // Keep the list and its focused controls mounted while new filters load.
      if (!url || stopped || context !== previousContext)
        view.value = undefined;
      missing.value = false;
      failed.value = false;
      if (!url || stopped) return;
      const controller = new AbortController();
      const load = createViewLoader(url, (next, notFound) => {
        view.value = next as T;
        missing.value = notFound;
      });
      let retry: number | undefined;
      let latest = 0;
      async function refresh() {
        const request = ++latest;
        window.clearTimeout(retry);
        try {
          await load(controller.signal);
          if (!controller.signal.aborted && request === latest)
            failed.value = false;
        } catch {
          if (controller.signal.aborted || request !== latest) return;
          failed.value = true;
          retry = window.setTimeout(() => void refresh(), 1000);
        }
      }
      const unsubscribe = watch(updates, refresh);
      cleanup(() => {
        unsubscribe();
        controller.abort();
        window.clearTimeout(retry);
      });
      void refresh();
    },
    { immediate: true, flush: "sync" },
  );
  return { view, missing, failed };
}

export function useLiveViews(
  sidebarUrl: Readonly<Ref<string>>,
  listUrl: Readonly<Ref<string | undefined>>,
  panelUrl: Readonly<Ref<string | undefined>>,
  listContext: Readonly<Ref<string>>,
) {
  const updates = ref(0);
  const connection = ref<"offline" | "schemaChanged" | null>(null);
  const stopped = computed(() => connection.value === "schemaChanged");
  const sidebar = useRegion<Sidebar>(sidebarUrl, updates, stopped);
  const list = useRegion<ListResponse>(listUrl, updates, stopped, listContext);
  const panel = useRegion<PanelResponse>(panelUrl, updates, stopped);
  const notice = computed(
    () =>
      connection.value ??
      (sidebar.failed.value || list.failed.value || panel.failed.value
        ? "loadFailed"
        : null),
  );
  let source: EventSource;
  let offlineTimer: number | undefined;

  function disconnected() {
    offlineTimer ??= window.setTimeout(() => {
      connection.value = "offline";
    }, 2000);
  }
  function stop() {
    source.close();
    window.clearTimeout(offlineTimer);
  }
  onMounted(() => {
    source = new EventSource("/api/events");
    source.onopen = () => {
      window.clearTimeout(offlineTimer);
      offlineTimer = undefined;
      connection.value = null;
    };
    // The server sends the current cursor on every connection, including reconnects.
    source.onmessage = () => {
      updates.value++;
    };
    source.onerror = disconnected;
    source.addEventListener("schema_changed", () => {
      stop();
      connection.value = "schemaChanged";
    });
    disconnected();
  });
  onUnmounted(stop);
  return {
    sidebar: sidebar.view,
    list: list.view,
    panel: panel.view,
    missingProject: sidebar.missing,
    notice,
  };
}
