// Screenshots of UI states for a human or an agent to look at.
//
//   bun scripts/shots.ts [--width 1400] [--height 800] [--dark] [--out dir]
//     [--data worst] [--cli '["create","--title","Child","--parent","2"]'] step...
//
// A step starting with "/" opens that path and query on the demo server.
// Any other step is a Playwright key ("j", "Enter", "Shift+Slash"; "Slash" for /).
// --data seeds the Store with a fixture from scripts/fixtures.ts instead of #1 and #2.
// Each step saves one PNG after the page settles, and the script prints its path.
// For the standard review set, run scripts/review-shots.ts instead.
import { chromium } from "@playwright/test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { capture } from "./capture";
import { withDemo } from "./demo";
import { fixtures, type FixtureName } from "./fixtures";
import { checkFreshBuild } from "./fresh";

const { values, positionals: steps } = parseArgs({
  allowPositionals: true,
  options: {
    width: { type: "string", default: "1400" },
    height: { type: "string", default: "800" },
    out: { type: "string" },
    dark: { type: "boolean", default: false },
    cli: { type: "string", multiple: true, default: [] },
    data: { type: "string" },
  },
});
const data = values.data;
if (data !== undefined && !(data in fixtures))
  throw new Error("--data takes one of: " + Object.keys(fixtures).join(", "));
if (!steps.length) throw new Error("Pass at least one step, such as /");
checkFreshBuild();
const out = values.out ?? mkdtempSync(join(tmpdir(), "birka-shots-"));

const browser = await chromium.launch();
try {
  await withDemo(
    async (demo) => {
      for (const args of values.cli)
        demo.cli(...(JSON.parse(args) as string[]));
      const paths = await capture(browser, demo.url, {
        width: Number(values.width),
        height: Number(values.height),
        dark: values.dark,
        out,
        steps,
      });
      for (const path of paths) console.info(path);
    },
    undefined,
    data === undefined ? undefined : fixtures[data as FixtureName],
  );
} finally {
  await browser.close();
}
