import { expect, test, type Locator, type Page } from "@playwright/test";
import { withDemo } from "../../scripts/demo";

const helpButton = (page: Page) =>
  page.getByRole("button", { name: "Keyboard shortcuts" });

async function width(target: Locator) {
  const box = await target.boundingBox();
  if (!box) throw new Error("no box");
  return box.width;
}

/** Waits until the element's CSS transitions have finished. */
async function settled(target: Locator) {
  await target.evaluate((element) =>
    Promise.all(element.getAnimations().map((animation) => animation.finished)),
  );
}

function channels(color: string) {
  const match = /rgba?\(([\d.]+), ([\d.]+), ([\d.]+)(?:, ([\d.]+))?\)/.exec(
    color,
  );
  if (!match) throw new Error("not an sRGB color: " + color);
  const [, r, g, b, alpha] = match;
  return {
    rgb: [r, g, b].map(Number),
    alpha: alpha === undefined ? 1 : Number(alpha),
  };
}

/** WCAG contrast ratio of two opaque sRGB colors. */
function contrast(first: string, second: string) {
  const luminance = (color: string) => {
    const weights = [0.2126, 0.7152, 0.0722];
    return channels(color).rgb.reduce((sum, value, index) => {
      const c = value / 255;
      const linear = c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
      return sum + (weights[index] ?? 0) * linear;
    }, 0);
  };
  const [a, b] = [luminance(first), luminance(second)];
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

const style = (target: Locator, property: string) =>
  target.evaluate(
    (element, name) => getComputedStyle(element).getPropertyValue(name),
    property,
  );

test("a button shows the press before the click opens help", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    const button = helpButton(page);
    const released = await width(button);
    await button.hover();
    await page.mouse.down();
    expect(await width(button)).toBeLessThan(released);
    await expect(page.getByRole("dialog")).toBeHidden();
    await page.mouse.up();
    await expect(
      page.getByRole("dialog", { name: "Keyboard shortcuts" }),
    ).toBeVisible();
  });
});

test("help opened from the keyboard focuses itself, not its close button", async ({
  page,
  browserName,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    await expect(page.getByRole("listbox")).toBeVisible();
    await page.keyboard.press("Shift+Slash");
    const help = page.getByRole("dialog", { name: "Keyboard shortcuts" });
    await expect(help).toBeFocused();
    // The open dialog is the focus; a ring around it would only add noise.
    await expect(help).toHaveCSS("outline-style", "none");
    // Safari moves Tab between buttons only with Option held.
    await page.keyboard.press(browserName === "webkit" ? "Alt+Tab" : "Tab");
    await expect(help.getByRole("button")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(help).toBeHidden();
  });
});

test("reduced motion keeps the press as a color change", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    const button = helpButton(page);
    await button.hover();
    await settled(button);
    const released = await width(button);
    const hovered = await style(button, "background-color");
    await page.mouse.down();
    expect(await style(button, "background-color")).not.toBe(hovered);
    expect(await width(button)).toBe(released);
    await page.mouse.up();
  });
});

for (const colorScheme of ["light", "dark"] as const)
  test(`increased contrast outlines controls and darkens muted text (${colorScheme})`, async ({
    page,
  }) => {
    await withDemo(async (demo) => {
      await page.emulateMedia({ colorScheme });
      await page.goto(demo.url);
      const list = page.getByRole("listbox");
      const labels = page.getByRole("button", { name: "Labels" });
      const number = list.locator(".number").first();
      await expect(number).toBeVisible();
      const edge = () => style(labels, "box-shadow");
      expect(channels(await edge()).alpha).toBe(0);

      await page.emulateMedia({ colorScheme, contrast: "more" });
      const surface = await style(page.getByRole("main"), "background-color");
      expect(contrast(await edge(), surface)).toBeGreaterThanOrEqual(3);
      expect(
        contrast(await style(number, "color"), surface),
      ).toBeGreaterThanOrEqual(7);
    });
  });
