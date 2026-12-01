import type { Browser, Request } from "@playwright/test";
import { mkdirSync } from "node:fs";
import { join } from "node:path";

export interface Shoot {
  width: number;
  height: number;
  dark: boolean;
  /** Directory for the PNGs; created if missing. */
  out: string;
  /**
   * A step starting with "/" opens that path and query on the demo server.
   * Any other step is a Playwright key ("j", "Enter", "Shift+Slash"; "Slash" for /).
   */
  steps: string[];
}

/** Saves one PNG per step after the page settles and returns their paths. */
export async function capture(browser: Browser, url: string, shoot: Shoot) {
  mkdirSync(shoot.out, { recursive: true });
  const page = await browser.newPage({
    viewport: { width: shoot.width, height: shoot.height },
    colorScheme: shoot.dark ? "dark" : "light",
  });
  try {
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
      // A frame taken mid-transition shows two states at once, such as two cursor rows.
      await page.evaluate(() =>
        Promise.all(
          document
            .getAnimations()
            .filter(
              (animation) =>
                animation.effect?.getTiming().iterations !== Infinity,
            )
            // A transition cancelled by a re-render rejects; its element has moved on.
            .map((animation) => animation.finished.catch(() => undefined)),
        ),
      );
      await frames();
    }

    const paths: string[] = [];
    for (const [index, step] of shoot.steps.entries()) {
      if (step.startsWith("/")) await page.goto(new URL(step, url).href);
      else await page.keyboard.press(step);
      await settle();
      const name = String(index + 1).padStart(2, "0");
      const path = join(shoot.out, `${name}-${step.replace(/\W+/g, "_")}.png`);
      await page.screenshot({ path });
      paths.push(path);
    }
    return paths;
  } finally {
    await page.close();
  }
}
