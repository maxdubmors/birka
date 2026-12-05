import { expect, test } from "bun:test";
import type { ActivityDetail } from "../../src/panel";
import { activityText } from "../../src/strings";

test("activity describes each Issue event, including combined content and label edits", () => {
  const examples: [ActivityDetail, string][] = [
    [
      { kind: "created", title: "Release", labels: ["Docs"] },
      "Created “Release” · Added labels: Docs",
    ],
    [
      {
        kind: "edited",
        title: "Notes",
        body_changed: true,
        revision: 3,
        labels: { add: ["Docs"], remove: ["Draft"] },
      },
      "Changed title to “Notes” · Edited the body · Revision 3 · Added labels: Docs · Removed labels: Draft",
    ],
    [
      {
        kind: "edited",
        title: null,
        body_changed: false,
        revision: null,
        labels: { add: [], remove: ["Draft"] },
      },
      "Removed labels: Draft",
    ],
    [{ kind: "parent_changed", parent: "42" }, "Moved under #42"],
    [{ kind: "parent_changed", parent: null }, "Removed parent"],
    [
      { kind: "moved", parent: "42", position: 2 },
      "Moved to position 2 under #42",
    ],
    [{ kind: "blocker_added", blocker: "5" }, "Added blocker #5"],
    [{ kind: "blocker_removed", blocker: "5" }, "Removed blocker #5"],
    [{ kind: "claimed" }, "Claimed this issue"],
    [
      { kind: "assigned", assignee: { full: "alice", short: "alice" } },
      "Assigned to alice",
    ],
    [{ kind: "assigned", assignee: null }, "Cleared assignee"],
    [
      { kind: "ref_added", reference: "github:42" },
      "Added reference github:42",
    ],
    [
      { kind: "ref_removed", reference: "github:42" },
      "Removed reference github:42",
    ],
    [{ kind: "closed", reason: "not_planned" }, "Closed · Not planned"],
    [{ kind: "reopened" }, "Reopened"],
    [{ kind: "comment", html: "<p>Notes</p>" }, "Commented"],
  ];
  for (const [entry, expected] of examples)
    expect(activityText(entry)).toBe(expected);
});
