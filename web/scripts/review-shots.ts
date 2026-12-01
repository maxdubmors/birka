// The screenshots a UI review compares (CODING_STANDARDS.md, Web UI): the
// keyboard cursor, the open panel, the shortcut help and the narrow layout, in
// light and dark, over a Store dense enough to judge the list.
//
//   bun scripts/review-shots.ts [--out dir]
//
// PNGs land in <out>/{light,dark,light-560,dark-560}/ and the script prints
// their paths. For the "before" set, run it before editing, or point BIRKA_BIN
// at a binary built from the base revision: the binary embeds its UI.
import { chromium } from "@playwright/test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { capture } from "./capture";
import { withDemo } from "./demo";
import { checkFreshBuild } from "./fresh";

const { values } = parseArgs({ options: { out: { type: "string" } } });
checkFreshBuild();
const out = values.out ?? mkdtempSync(join(tmpdir(), "birka-review-"));

/** Adds #3–#8 to the demo's closed #1 and open #2: every group, Labels, a tree, blockers, assignees and Markdown. */
function seed(cli: (...args: string[]) => string) {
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
}

// The cursor starts on #3: j and k move it, Enter opens #3 with its Markdown body.
const wide = ["/", "j", "k", "Enter", "Escape", "Shift+Slash"];
const narrow = ["/", "j", "k", "Enter"];

const browser = await chromium.launch();
try {
  await withDemo(async (demo) => {
    seed(demo.cli);
    for (const dark of [false, true])
      for (const [width, steps] of [
        [1400, wide],
        [560, narrow],
      ] as const) {
        const name = (dark ? "dark" : "light") + (width === 560 ? "-560" : "");
        const paths = await capture(browser, demo.url, {
          width,
          height: 800,
          dark,
          out: join(out, name),
          steps: [...steps],
        });
        for (const path of paths) console.info(path);
      }
  });
} finally {
  await browser.close();
}
