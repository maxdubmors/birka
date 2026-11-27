export interface IssueList {
  seq: number;
  project: string | null;
  issues: { number: number; title: string; state: "open" | "closed" }[];
}

type RequestList = (url: string, init: RequestInit) => Promise<Response>;

/** The validator belongs to the last displayed snapshot of this region. */
export function createListLoader(
  project: string | undefined,
  display: (view: IssueList, missing: boolean) => void,
  request: RequestList = fetch,
) {
  let selected = project;
  let seq = -1;
  let tag: string | null = null;
  let store: string | null = null;
  let requested = 0;
  let lastApplied = 0;
  return async (signal: AbortSignal) => {
    const order = ++requested;
    const url =
      selected === undefined
        ? "/api/list"
        : `/api/list?${new URLSearchParams({ project: selected }).toString()}`;
    const response = await request(url, {
      signal,
      headers: tag === null ? {} : { "If-None-Match": tag },
    });
    if (response.status === 304) return;
    const missing = response.status === 404;
    if (!response.ok && !missing)
      throw new Error(`HTTP ${String(response.status)}`);
    const view = (await response.json()) as IssueList;
    const identity = response.headers.get("birka-store");
    // Sequence numbers are comparable only within a Store. A late reply
    // from a former listener must not switch the page back to that Store.
    if (
      signal.aborted ||
      (identity === store ? view.seq < seq : order < lastApplied)
    )
      return;
    seq = view.seq;
    tag = response.headers.get("ETag");
    store = identity;
    lastApplied = Math.max(lastApplied, order);
    selected ??= view.project ?? undefined;
    display(view, missing);
  };
}
