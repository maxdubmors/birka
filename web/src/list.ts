export interface Snapshot {
  seq: number;
  project: string | null;
  archived: boolean;
}

export interface IssueLink {
  number: string;
  title: string;
  state: "open" | "closed";
}

export interface Actor {
  full: string;
  short: string;
  display?: string;
  source?: string;
}

export function actorText(actor: Actor): string {
  return actor.display ?? actor.short;
}

export function actorTitle(actor: Actor): string {
  return actor.source ? `${actor.full} (${actor.source})` : actor.full;
}

export interface Sidebar extends Snapshot {
  projects: string[];
  trees: IssueLink[];
  working: (IssueLink & { assignee: Actor })[];
}

export interface IssueRow extends IssueLink {
  children: { closed: number; total: number };
  open_blockers: string[];
  labels: string[];
  assignee: Actor | null;
  updated_at: string;
}

export type GroupKind = "frontier" | "in_progress" | "blocked" | "closed";

export interface IssueList extends Snapshot {
  kind: "groups";
  breadcrumbs: IssueLink[];
  groups: { kind: GroupKind; issues: IssueRow[] }[];
  filter_options: { labels: string[]; assignees: Actor[] };
  label_aliases?: Record<string, string>;
  former_assignee?: Actor;
}

export type ListResponse =
  | IssueList
  | (Snapshot & { kind: "location"; parent: string | null })
  | (Snapshot & { kind: "missing_issue" });

type RequestView = (url: string, init: RequestInit) => Promise<Response>;

/** The validator belongs to the last displayed snapshot of this region. */
export function createViewLoader(
  url: string,
  display: (view: Snapshot, missing: boolean) => void,
  request: RequestView = fetch,
) {
  let seq = -1;
  let tag: string | null = null;
  let store: string | null = null;
  let requested = 0;
  let lastApplied = 0;
  return async (signal: AbortSignal) => {
    const order = ++requested;
    const response = await request(url, {
      signal,
      headers: tag === null ? {} : { "If-None-Match": tag },
    });
    if (response.status === 304) return;
    const missing = response.status === 404;
    if (!response.ok && !missing)
      throw new Error(`HTTP ${String(response.status)}`);
    const view = (await response.json()) as Snapshot;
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
    display(view, missing);
  };
}
