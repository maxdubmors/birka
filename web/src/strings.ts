import { actorText } from "./list";
import type { ActivityDetail } from "./panel";

export const strings = {
  brand: "birka",
  projects: "Projects",
  archived: "В архиве",
  views: "Views",
  all: "All issues",
  issues: "Issues",
  nextIssue: "Next issue",
  previousIssue: "Previous issue",
  openIssue: "Open issue",
  openChildren: "Open children",
  parentList: "Go up one level",
  focusSearch: "Focus search",
  clearSearch: "Clear search",
  showHelp: "Keyboard shortcuts",
  closeHelp: "Close shortcuts",
  search: "Search issues",
  searchProject: "Search entire project",
  noMatches: "No matching issues.",
  hideClosed: "Hide closed",
  loose: "Without parent",
  trees: "Trees",
  working: "Currently working",
  frontier: "Frontier",
  in_progress: "In progress",
  blocked: "Blocked",
  closed: "Closed",
  open: "Open",
  completed: "Completed",
  not_planned: "Not planned",
  panel: "Issue details",
  closePanel: "Close panel",
  status: "Status",
  assignee: "Assignee",
  anyAssignee: "Any assignee",
  actors: "Actors",
  unassigned: "Unassigned",
  labels: "Labels",
  author: "Author",
  revision: "Revision",
  childrenHeading: "Children",
  blockedByHeading: "Blocked by",
  blocks: "Blocks",
  externalRefs: "External references",
  activity: "Activity",
  breadcrumb: "Breadcrumb",
  empty: "No issues yet.",
  emptyLoose: "No standalone issues.",
  emptyTree: "This issue has no children.",
  noProject: "Run birka init to create a project.",
  loading: "Loading…",
  offline: "Offline",
  schemaChanged: "The Store schema changed. Restart birka serve.",
  missing: "Project not found.",
  missingIssue: "Issue not found.",
  loadFailed: "Could not load issues. Retrying…",
  children: (title: string, closed: number, total: number) =>
    `Children of ${title}: ${String(closed)}/${String(total)} closed`,
  blockedBy: (number: string) => `Blocked by #${number}`,
  showPath: "Show full path",
};

export function activityText(event: ActivityDetail): string {
  const added = (names: string[]) =>
    names.length ? "Added labels: " + names.join(", ") : "";
  switch (event.kind) {
    case "created":
      return [`Created “${event.title}”`, added(event.labels)]
        .filter(Boolean)
        .join(" · ");
    case "edited":
      return [
        event.title && `Changed title to “${event.title}”`,
        event.body_changed && "Edited the body",
        event.revision && `Revision ${String(event.revision)}`,
        added(event.labels.add),
        event.labels.remove.length > 0 &&
          "Removed labels: " + event.labels.remove.join(", "),
      ]
        .filter(Boolean)
        .join(" · ");
    case "parent_changed":
      return event.parent ? `Moved under #${event.parent}` : "Removed parent";
    case "moved":
      return `Moved to position ${String(event.position)} under #${event.parent}`;
    case "blocker_added":
      return `Added blocker #${event.blocker}`;
    case "blocker_removed":
      return `Removed blocker #${event.blocker}`;
    case "claimed":
      return "Claimed this issue";
    case "assigned":
      return event.assignee
        ? `Assigned to ${actorText(event.assignee)}`
        : "Cleared assignee";
    case "ref_added":
      return `Added reference ${event.reference}`;
    case "ref_removed":
      return `Removed reference ${event.reference}`;
    case "closed":
      return `Closed · ${strings[event.reason]}`;
    case "reopened":
      return "Reopened";
    case "comment":
      return "Commented";
  }
}
