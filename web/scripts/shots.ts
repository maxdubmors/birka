// Screenshots of UI states for a human or an agent to look at.
//
//   bun scripts/shots.ts [--width 1400] [--height 800] [--dark] [--out dir]
//     [--cli '["create","--title","Child","--parent","2"]'] step...
//
// A step starting with "/" opens that path and query on the demo server.
// Any other step is a Playwright key ("j", "Enter", "Shift+Slash"; "Slash" for /).
// Each step saves one PNG after the page settles, and the script prints its path.
import { chromium, type Request } from "@playwright/test";
import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { withDemo } from "./demo";
import { checkFreshBuild } from "./fresh";

const { values, positionals: steps } = parseArgs({
  allowPositionals: true,
  options: {
    width: { type: "string", default: "1400" },
    height: { type: "string", default: "800" },
    out: { type: "string" },
    dark: { type: "boolean", default: false },
    cli: { type: "string", multiple: true, default: [] },
  },
});
if (!steps.length) throw new Error("Pass at least one step, such as /");
checkFreshBuild();
const out = values.out ?? mkdtempSync(join(tmpdir(), "birka-shots-"));
mkdirSync(out, { recursive: true });

const browser = await chromium.launch();
try {
  const page = await browser.newPage({
    viewport: { width: Number(values.width), height: Number(values.height) },
    colorScheme: values.dark ? "dark" : "light",
  });
  // The live update stream never finishes. Every other request settles the page.
  const pending = new Map<Request, Promise<void>>();
  page.on("request", (request) => {
    if (new URL(request.url()).pathname === "/api/events") return;
    pending.set(
      request,
      new Promise<void>((resolve) => {
        const done = (finished: Request) => {
          if (finished !== request) return;
          pending.delete(request);
          resolve();
        };
        page.on("requestfinished", done);
        page.on("requestfailed", done);
      }),
    );
  });
  const frames = () =>
    page.evaluate(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve)),
        ),
    );
  async function settle() {
    // A key changes the route first. Its requests start within a frame.
    do {
      await frames();
      await Promise.all(pending.values());
    } while (pending.size);
    await page.evaluate(() => document.fonts.ready);
    await frames();
  }

  await withDemo(async (demo) => {
    for (const args of values.cli) demo.cli(...(JSON.parse(args) as string[]));
    for (const [index, step] of steps.entries()) {
      if (step.startsWith("/")) await page.goto(new URL(step, demo.url).href);
      else await page.keyboard.press(step);
      await settle();
      const name = String(index + 1).padStart(2, "0");
      const path = join(out, `${name}-${step.replace(/\W+/g, "_")}.png`);
      await page.screenshot({ path });
      console.info(path);
    }
  });
} finally {
  await browser.close();
}
