import { expect, test, type Page } from "@playwright/test";
import { withDemo } from "../../scripts/demo";

// Below 921px the Issue panel lies over the list, pinned to the right edge.
const narrow = { width: 800, height: 700 };

interface Transition {
  type: string;
  property: string;
  /** Horizontal offset of the transform at the transition's start and end. */
  from: number;
  to: number;
}

declare global {
  interface Window {
    panelTransitions: Transition[];
    panelElement?: Element;
  }
}

/** Records the CSS transitions of the panel from the first navigation on. */
async function recordPanelTransitions(page: Page) {
  await page.addInitScript(() => {
    window.panelTransitions = [];
    for (const type of ["transitionstart", "transitioncancel"])
      document.addEventListener(
        type,
        (event) => {
          const { target, propertyName } = event as TransitionEvent;
          if (
            !(target instanceof Element) ||
            target.getAttribute("aria-label") !== "Issue details"
          )
            return;
          const animation = target
            .getAnimations()
            .find(
              (running) =>
                running instanceof CSSTransition &&
                running.transitionProperty === propertyName,
            );
          // Keyframes keep percentages, so seek the transition and read the
          // resolved matrix instead. Seeking short of the end keeps it running.
          const offsetAt = (time: number) => {
            if (!animation) return 0;
            const saved = animation.currentTime;
            animation.currentTime = time;
            const matrix = new DOMMatrixReadOnly(
              getComputedStyle(target).transform,
            );
            animation.currentTime = saved;
            return Math.round(matrix.m41);
          };
          const end = Number(animation?.effect?.getComputedTiming().endTime);
          window.panelTransitions.push({
            type,
            property: propertyName,
            from: offsetAt(0),
            to: offsetAt(end - 1),
          });
        },
        true,
      );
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
    expect(opening).toMatchObject({ type: "transitionstart", to: 0 });
    expect(opening?.property).toBe("transform");
    expect(opening?.from).toBeGreaterThan(width);

    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    const [closing] = await transitions(page);
    expect(closing).toMatchObject({
      type: "transitionstart",
      property: "transform",
      from: 0,
    });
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
    await page.keyboard.press("Escape");
    // Reopen once the exit is under way, before it reaches the edge.
    await expect
      .poll(() =>
        page.evaluate(() =>
          window.panelElement
            ? new DOMMatrixReadOnly(
                getComputedStyle(window.panelElement).transform,
              ).m41
            : 0,
        ),
      )
      .toBeGreaterThan(0);
    await page.keyboard.press("Enter");
    await expect(panel.getByRole("heading", { level: 2 })).toBeVisible();
    await panel.evaluate((element) =>
      Promise.all(element.getAnimations().map((running) => running.finished)),
    );
    expect(
      await panel.evaluate((element) => element === window.panelElement),
    ).toBe(true);
    // The reversal starts where the exit stopped, short of the full width.
    const [exit, reversal] = (await transitions(page)).filter(
      (entry) => entry.type === "transitionstart",
    );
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
