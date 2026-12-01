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
import { demo as seed } from "./fixtures";
import { checkFreshBuild } from "./fresh";

const { values } = parseArgs({ options: { out: { type: "string" } } });
checkFreshBuild();
const out = values.out ?? mkdtempSync(join(tmpdir(), "birka-review-"));

// The cursor starts on #3: j and k move it, Enter opens #3 with its Markdown body.
const wide = ["/", "j", "k", "Enter", "Escape", "Shift+Slash"];
const narrow = ["/", "j", "k", "Enter"];

const browser = await chromium.launch();
try {
  await withDemo(
    async (demo) => {
      for (const dark of [false, true])
        for (const [width, steps] of [
          [1400, wide],
          [560, narrow],
        ] as const) {
          const name =
            (dark ? "dark" : "light") + (width === 560 ? "-560" : "");
          const paths = await capture(browser, demo.url, {
            width,
            height: 800,
            dark,
            out: join(out, name),
            steps: [...steps],
          });
          for (const path of paths) console.info(path);
        }
    },
    undefined,
    seed,
  );
} finally {
  await browser.close();
}
