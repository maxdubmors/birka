// Stores the UI is checked against: the dense demo, the realistic worst case,
// no Issues, one Issue and 1,000 rows. Every fixture enters through the CLI and
// `birka import`, the same boundary as real data, so a fix shows in the UI only
// if the UI handles the data. `bun run dev` serves all of them behind a dev-only
// switch, and `bun scripts/shots.ts --data worst /` photographs one.
import { writeFileSync } from "node:fs";
import { join } from "node:path";

type Cli = (...args: string[]) => string;
/** Seeds an empty Store from the temporary directory `dir`, which the CLI runs in. */
export type Seed = (cli: Cli, dir: string) => void;

interface SnapshotIssue {
  ref: string;
  number?: number;
  title: string;
  body?: string;
  state?: "open" | "closed";
  reason?: "completed" | "not_planned";
  created_at: string;
  closed_at?: string;
  author?: string;
  labels?: string[];
  parent?: string;
  blocked_by?: string[];
  comments?: { author: string; at: string; body: string }[];
  refs?: { system: string; key: string; url?: string }[];
}

function importIssues(
  cli: Cli,
  dir: string,
  labels: string[],
  issues: SnapshotIssue[],
) {
  const path = join(dir, "snapshot.json");
  const snapshot = {
    version: 1,
    source: "fixture",
    labels: labels.map((name) => ({ name })),
    issues: issues.map(({ refs, state = "open", ...issue }) => ({
      body: "",
      author: "fixture",
      labels: [],
      blocked_by: [],
      comments: [],
      state,
      reason: state === "closed" ? "completed" : undefined,
      closed_at: state === "closed" ? issue.created_at : undefined,
      ...issue,
      // The first reference names the source Issue and must be unique.
      refs: [{ system: "fixture", key: issue.ref }, ...(refs ?? [])],
    })),
  };
  writeFileSync(path, JSON.stringify(snapshot));
  cli("import", path);
}

/** Times relative to the moment the Store is seeded. */
function ago(minutes: number) {
  return new Date(Date.now() - minutes * 60_000).toISOString();
}
const hour = 60;
const day = 24 * hour;

/** The two Issues every e2e test starts from: closed #1 and open #2. */
export const basic: Seed = (cli) => {
  cli("init", "Demo");
  cli("create", "--title", "Review the release notes");
  cli("create", "--title", "Publish the first build");
  cli("close", "1");
};

/** Adds #3–#8 to `basic`: every group, Labels, a tree, blockers, assignees and Markdown. */
export const demo: Seed = (cli, dir) => {
  basic(cli, dir);
  for (const label of ["web", "core", "bug"]) cli("label", "create", label);
  const body = [
    "Move the web UI to a **warmer** look.",
    "",
    "- system fonts",
    "- `ui-sans-serif` instead of a bundled face",
    "",
    "> The keyboard cursor stays visible.",
    "",
    "Follows #1 and #2.",
  ].join("\n");
  cli("create", "--title", "Web UI look", "--label", "web", "--body", body);
  const rest = [
    [
      "create",
      "--title",
      "Fonts from the system stack",
      "--label",
      "web",
      "--parent",
      "3",
    ],
    [
      "create",
      "--title",
      "Status tones for Issue states",
      "--label",
      "web",
      "--parent",
      "3",
    ],
    [
      "create",
      "--title",
      "Window frame with surfaces and seams",
      "--parent",
      "3",
      "--blocked-by",
      "5",
    ],
    [
      "create",
      "--title",
      "Import GitHub Issues with comments in one pass",
      "--label",
      "core",
      "--label",
      "bug",
    ],
    ["create", "--title", "Document the adapter contract", "--blocked-by", "7"],
    ["claim", "4", "--actor", "maria"],
    ["claim", "7", "--actor", "agent:claude"],
    ["comment", "3", "--body", "Rows read better at 40px.", "--actor", "maria"],
    ["close", "5"],
  ];
  for (const args of rest) cli(...args);
};

export const empty: Seed = (cli) => {
  cli("init", "Demo");
};

/** One of everything, so every count reads 1. */
export const one: Seed = (cli) => {
  cli("init", "Demo");
  cli("label", "create", "web");
  cli("create", "--title", "Publish the first build", "--label", "web");
  cli("comment", "1", "--body", "Done locally.", "--actor", "maria");
  cli("claim", "1", "--actor", "maria");
};

/** An unpaginated list of 1,000 open Issues, some with Labels. */
export const rows1000: Seed = (cli, dir) => {
  cli("init", "Demo");
  const labels = ["web", "core", "bug", "docs"];
  importIssues(
    cli,
    dir,
    labels,
    Array.from({ length: 1000 }, (_, i) => ({
      ref: String(i + 1),
      title: `Investigate report ${String(i + 1)} from the nightly import`,
      created_at: ago(i * 7),
      labels: i % 3 ? [] : [labels[i % labels.length] ?? "web"],
    })),
  );
};

const project =
  "northwind-industries-holdings.platform-infrastructure-migration";
const people = {
  email: "bartholomew.fitzgerald@northwind-industries-holdings.example.com",
  polish: "Aleksandra Wiśniewska-Kowalczyk",
  short: "J",
  session: "agent:claude-code-session-9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f",
};
const manyLabels = [
  "design",
  "frontend",
  "q3",
  "urgent",
  "needs-review",
  "backend",
  "api",
  "security",
  "performance",
  "a11y",
  "i18n",
  "docs",
];
const body = [
  "## Steps",
  "",
  "1. Export the workspace from https://example.com/workspaces/acme/projects/q3-launch/docs/9f8e7d6c5b4a?tab=comments&filter=unresolved",
  "2. Run `birka import --from github northwind-industries-holdings/platform-infrastructure-migration --dry-run --json`",
  "",
  "```",
  "thread 'main' panicked at crates/birka-core/src/store/migrate.rs:212:9: called `Result::unwrap()` on an `Err` value: SqliteFailure(Error { code: DatabaseBusy, extended_code: 5 }, Some(\"database is locked\"))",
  "```",
  "",
  "| Source | Issues | Comments | Labels | Attachments | Duration | Peak RSS | Retries | Exit |",
  "| --- | --- | --- | --- | --- | --- | --- | --- | --- |",
  "| github | 12,845 | 98,311 | 214 | 3,902 | 14m 07s | 1.8 GiB | 3 | 12 |",
  "",
  "![Import timeline](/attachments/import-timeline.png)",
  "",
  "Literal markup stays text: <script>alert(1)</script> &amp; **not a tag**.",
].join("\n");

/**
 * Data a busy Project produces: unbreakable URLs and identifiers, long and
 * one-letter titles, RTL, CJK and stacked diacritics, twelve Labels on one row,
 * many blockers, five-digit numbers, a deep tree, long Actor names, a large
 * child list, old and odd timestamps. The longest Project name the CLI accepts
 * is bound, among others.
 */
export const worst: Seed = (cli, dir) => {
  for (const name of ["j", "Q3-launch", "ops"]) {
    cli("init", name);
    cli("project", "unbind");
  }
  cli("init", project);
  const labels = [
    "customer-feedback-from-enterprise-onboarding",
    "Benachrichtigungseinstellungen",
    "regression",
    ...manyLabels,
  ];
  // One frontier of 1,284 children, most of them closed, under the first row.
  const children: SnapshotIssue[] = Array.from({ length: 1284 }, (_, i) => ({
    ref: `child-${String(i)}`,
    number: 20000 + i,
    title: `Re-import attachment batch ${String(i + 1)} of 1,284`,
    created_at: ago(400 * day - i * hour),
    state: i < 1197 ? "closed" : "open",
    parent: "import",
  }));
  // A chain six levels deep, each title long enough to wrap in the breadcrumb.
  const chain = [
    "Platform infrastructure migration to the new region",
    "Move the Store to a write-ahead log with periodic checkpoints",
    "Benchmark checkpoint intervals under concurrent writers",
    "Collect fsync latencies on the slowest supported filesystem",
    "Script the APFS and ext4 runs so they can repeat nightly",
    "Upload the raw latency histograms",
  ].map((title, i): SnapshotIssue => ({
    ref: `depth-${String(i)}`,
    number: 9990 + i,
    title,
    created_at: ago((30 - i) * day),
    ...(i ? { parent: `depth-${String(i - 1)}` } : {}),
  }));
  const blockers: SnapshotIssue[] = Array.from({ length: 9 }, (_, i) => ({
    ref: `blocker-${String(i)}`,
    number: 13001 + i * 117,
    title: `Rotate the signing key in region ${["eu-central-1", "us-east-2", "ap-southeast-1"][i % 3] ?? ""}`,
    created_at: ago((i + 2) * day),
  }));
  importIssues(cli, dir, labels, [
    {
      ref: "import",
      number: 12845,
      title:
        "Import fails for https://example.com/workspaces/acme/projects/q3-launch/docs/9f8e7d6c5b4a?tab=comments&filter=unresolved when the export contains attachments",
      body,
      created_at: ago(3 * 365 * day),
      author: "github:bartholomew-fitzgerald-northwind",
      labels: ["customer-feedback-from-enterprise-onboarding", "regression"],
      comments: Array.from({ length: 24 }, (_, i) => ({
        author: Object.values(people)[i % 4] ?? people.short,
        at: ago(3 * 365 * day - i * 40 * day),
        body:
          i % 4 === 1
            ? "Still failing on IMG_20250914_183022_HDR_portrait_edited_edited.HEIC, see https://example.com/workspaces/acme/projects/q3-launch/docs/9f8e7d6c5b4a?tab=comments&filter=unresolved"
            : "+1",
      })),
      refs: [
        {
          system: "github",
          key: "northwind-industries-holdings/platform-infrastructure-migration#12845",
          url: "https://github.com/northwind-industries-holdings/platform-infrastructure-migration/issues/12845",
        },
        { system: "zendesk", key: "TICKET-2025-09-14-000418" },
      ],
    },
    {
      ref: "panic",
      number: 12846,
      title:
        "thread 'main' panicked at crates/birka-core/src/store/migrate.rs:212:9: called `Result::unwrap()` on an `Err` value: SqliteFailure(Error { code: DatabaseBusy, extended_code: 5 }, Some(\"database is locked\"))",
      created_at: ago(11 * 30 * day),
      labels: manyLabels,
    },
    {
      ref: "german",
      number: 12847,
      title: "Benachrichtigungseinstellungen",
      created_at: ago(12 * day),
      labels: ["Benachrichtigungseinstellungen", "i18n"],
      blocked_by: blockers.map((issue) => issue.ref),
    },
    {
      ref: "x",
      number: 12848,
      title: "x",
      created_at: ago(5),
    },
    {
      ref: "arabic",
      number: 12849,
      title: "إصلاح خطأ تسجيل الدخول عند استخدام البريد الإلكتروني (#12845)",
      created_at: ago(2 * day),
      labels: ["i18n"],
    },
    {
      ref: "cjk",
      number: 12850,
      title: "修复导入时附件丢失的问题并更新文档说明以及迁移指南中的示例代码",
      created_at: ago(3 * hour),
    },
    {
      ref: "viet",
      number: 12851,
      title: "Đặng Thị Ngọc Hân báo lỗi đồng bộ hóa ở chế độ ngoại tuyến",
      created_at: ago(26 * hour),
    },
    {
      ref: "emoji",
      number: 12852,
      title: "👩🏽‍💻 Pair on the 🦊 crash",
      created_at: ago(40 * day),
    },
    {
      ref: "markup",
      number: 12853,
      title: "XSS: <img src=x onerror=alert(1)> in **titles** & &amp; entities",
      created_at: ago(7 * day),
      labels: ["security"],
    },
    {
      ref: "spaces",
      number: 12854,
      title: "  Fix   double  spaces  in   imported titles ",
      created_at: ago(90 * day),
    },
    ...["Flaky test", "Flaky test", "Flaky test"].map(
      (title, i): SnapshotIssue => ({
        ref: `flaky-${String(i)}`,
        number: 12855 + i,
        title,
        created_at: ago((i + 1) * hour),
      }),
    ),
    {
      ref: "epoch",
      number: 12858,
      title: "Converter defaults a missing date to the epoch",
      created_at: "1970-01-01T00:00:00Z",
      state: "closed",
    },
    ...blockers,
    ...chain,
    ...children,
  ]);
  cli("edit", "12850", "--assignee", people.email);
  cli("edit", "12851", "--assignee", people.polish);
  cli("edit", "12848", "--assignee", people.short);
  cli("edit", "12846", "--assignee", people.session);
  cli("edit", "9995", "--assignee", people.email);
};

export const fixtures = {
  demo,
  worst,
  empty,
  one,
  "1000": rows1000,
} satisfies Record<string, Seed>;
export type FixtureName = keyof typeof fixtures;
