import { expect, test, type Page } from "@playwright/test";
import { withDemo } from "../../scripts/demo";

// Below 921px the Issue panel lies over the list, pinned to the right edge.
const narrow = { width: 800, height: 700 };

interface Transition {
  property: string;
  /** Horizontal offset of the transform at the transition's start and end. */
  from: number;
  to: number;
}

declare global {
  interface Window {
    panelTransitions: Transition[];
    panelElement?: Element;
    /** Pause the next exit halfway, so a reopening reliably finds it running. */
    holdExit?: boolean;
  }
}

/**
 * Records each CSS transition the panel starts, from the first navigation on.
 *
 * Every panel transition follows a DOM change: the panel's insertion or its
 * class. The observer reads the new transitions in a microtask of that change,
 * before a frame passes. Transition events come a frame or more later, and on
 * a loaded WebKit after a short transition has finished and left
 * `getAnimations()`. WebKit creates a reversal only in its next frame, so
 * `transitionrun` records that one.
 */
async function recordPanelTransitions(page: Page) {
  await page.addInitScript(() => {
    window.panelTransitions = [];
    const seen = new WeakSet<Animation>();
    const record = () => {
      const panel = document.querySelector('[aria-label="Issue details"]');
      if (!panel) return;
      for (const animation of panel.getAnimations()) {
        if (!(animation instanceof CSSTransition) || seen.has(animation))
          continue;
        seen.add(animation);
        // Keyframes keep percentages, so seek the transition and read the
        // resolved matrix instead. Seeking short of the end keeps it running.
        const offsetAt = (time: number) => {
          const saved = animation.currentTime;
          animation.currentTime = time;
          const matrix = new DOMMatrixReadOnly(
            getComputedStyle(panel).transform,
          );
          animation.currentTime = saved;
          return Math.round(matrix.m41);
        };
        const end = Number(animation.effect?.getComputedTiming().endTime);
        const transition = {
          property: animation.transitionProperty,
          from: offsetAt(0),
          to: offsetAt(end - 1),
        };
        window.panelTransitions.push(transition);
        if (window.holdExit && transition.to > transition.from) {
          window.holdExit = false;
          animation.pause();
          animation.currentTime = end / 2;
        }
      }
    };
    document.addEventListener("transitionrun", record, true);
    new MutationObserver(record).observe(document, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["class"],
    });
  });
}

const transitions = (page: Page) =>
  page.evaluate(() => window.panelTransitions.splice(0));

async function openFirstIssue(page: Page, url: string) {
  await page.setViewportSize(narrow);
  await page.goto(url);
  await expect(page.getByRole("listbox")).toBeVisible();
  await page.keyboard.press("Enter");
  const panel = page.getByRole("complementary", { name: "Issue details" });
  await expect(panel.getByRole("heading", { level: 2 })).toBeVisible();
  await panel.evaluate((element) =>
    Promise.all(element.getAnimations().map((running) => running.finished)),
  );
  return panel;
}

test("the narrow panel slides in from the right edge and leaves the same way", async ({
  page,
}) => {
  await recordPanelTransitions(page);
  await withDemo(async (demo) => {
    const panel = await openFirstIssue(page, demo.url);
    const width = (await panel.boundingBox())?.width ?? 0;
    expect(width).toBeGreaterThan(0);
    const [opening] = await transitions(page);
    expect(opening).toMatchObject({ property: "transform", to: 0 });
    expect(opening?.from).toBeGreaterThan(width);

    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    const [closing] = await transitions(page);
    expect(closing).toMatchObject({ property: "transform", from: 0 });
    expect(closing?.to).toBeGreaterThan(width);
  });
});

test("reopening mid-exit turns the same panel back without a jump", async ({
  page,
}) => {
  await recordPanelTransitions(page);
  await withDemo(async (demo) => {
    const panel = await openFirstIssue(page, demo.url);
    await panel.evaluate((element) => {
      window.panelElement = element;
    });
    await transitions(page);
    // Reopen while the exit is held halfway, before it reaches the edge. A
    // reopening a few milliseconds into the exit would make the reversal as
    // short, too short to observe on a loaded runner.
    await page.evaluate(() => {
      window.holdExit = true;
    });
    await page.keyboard.press("Escape");
    await expect.poll(() => page.evaluate(() => window.holdExit)).toBe(false);
    await page.keyboard.press("Enter");
    await expect(panel.getByRole("heading", { level: 2 })).toBeVisible();
    await panel.evaluate((element) =>
      Promise.all(element.getAnimations().map((running) => running.finished)),
    );
    expect(
      await panel.evaluate((element) => element === window.panelElement),
    ).toBe(true);
    // The reversal starts where the exit stopped, short of the full width.
    const [exit, reversal] = await transitions(page);
    expect(exit?.from).toBe(0);
    expect(reversal?.to).toBe(0);
    expect(reversal?.from).toBeGreaterThan(0);
    expect(reversal?.from).toBeLessThan(exit?.to ?? 0);
    await expect(panel).toHaveCSS("transform", "none");
  });
});

test("j and k change the narrow panel's Issue without moving the panel", async ({
  page,
}) => {
  await recordPanelTransitions(page);
  await withDemo(async (demo) => {
    demo.cli("create", "--title", "Announce the release");
    const panel = await openFirstIssue(page, demo.url);
    const heading = panel.getByRole("heading", { level: 2 });
    const first = await heading.textContent();
    await panel.evaluate((element) => {
      window.panelElement = element;
    });
    await transitions(page);
    await page.keyboard.press("j");
    await expect(heading).not.toHaveText(first ?? "");
    expect(
      await panel.evaluate((element) => element === window.panelElement),
    ).toBe(true);
    expect(await transitions(page)).toEqual([]);
  });
});

test("reduced motion fades the narrow panel instead of sliding it", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await recordPanelTransitions(page);
  await withDemo(async (demo) => {
    const panel = await openFirstIssue(page, demo.url);
    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    const properties = (await transitions(page)).map((entry) => entry.property);
    expect(properties).toEqual(["opacity", "opacity"]);
  });
});

test("in the dark theme the narrow panel is lighter than the list under it", async ({
  page,
}) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await withDemo(async (demo) => {
    const panel = await openFirstIssue(page, demo.url);
    const background = (target: typeof panel) =>
      target.evaluate((element) => getComputedStyle(element).backgroundColor);
    expect(await background(panel)).not.toBe(
      await background(page.getByRole("main")),
    );
  });
});
