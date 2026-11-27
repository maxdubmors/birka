import type { Actor, IssueLink, IssueRow, Snapshot } from "./list";

export type CloseReason = "completed" | "not_planned";

export type ActivityDetail =
  | { kind: "created"; title: string; labels: string[] }
  | {
      kind: "edited";
      title: string | null;
      body_changed: boolean;
      revision: number | null;
      labels: { add: string[]; remove: string[] };
    }
  | { kind: "parent_changed"; parent: string | null }
  | { kind: "moved"; parent: string; position: number }
  | { kind: "blocker_added" | "blocker_removed"; blocker: string }
  | { kind: "claimed" | "reopened" }
  | { kind: "assigned"; assignee: string | null }
  | { kind: "ref_added" | "ref_removed"; reference: string }
  | { kind: "closed"; reason: CloseReason }
  | { kind: "comment"; html: string };

export type ActivityEntry = ActivityDetail & {
  seq: number;
  at: string;
  actor: Actor;
};

export interface PanelIssue extends IssueLink {
  close_reason: CloseReason | null;
  assignee: Actor | null;
  labels: string[];
  author: string;
  revision: number;
  body_html: string;
  progress: IssueRow["children"];
  children: (IssueLink & {
    progress: IssueRow["children"];
    frontier: boolean;
  })[];
  blocked_by: IssueLink[];
  blocks: IssueLink[];
  external_refs: { label: string; href: string | null }[];
  activity: ActivityEntry[];
}

export interface PanelResponse extends Snapshot {
  issue: PanelIssue | null;
}
