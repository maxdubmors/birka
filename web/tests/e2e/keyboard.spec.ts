import { expect, test, type Page } from "@playwright/test";
import { withDemo } from "../../scripts/demo";

// Playwright's keyboard uses a US layout. Reproduce what a Russian keyboard
// sends for the same physical key, targeting whichever control has focus.
async function russianKey(
  page: Page,
  key: string,
  code: string,
  shiftKey = false,
) {
  await page.evaluate(
    (init) => {
      document.activeElement?.dispatchEvent(
        new KeyboardEvent("keydown", {
          ...init,
          bubbles: true,
          cancelable: true,
        }),
      );
    },
    { key, code, shiftKey },
  );
}

test("the list cursor opens and browses Issue details in visible order", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("create", "--title", "First child", "--parent", "2");
    demo.cli("create", "--title", "Second child", "--parent", "2");
    const url = demo.url + "/tree/2?assignee=";
    await page.goto(url);
    const list = page.getByRole("listbox", { name: "Issues" });
    const active = list.getByRole("option", { selected: true });
    await expect(active).toContainText("First child");
    await russianKey(page, "о", "KeyJ");
    await expect(list).toBeFocused();
    await expect(active).toContainText("Second child");
    const activeId = await list.getAttribute("aria-activedescendant");
    expect(activeId).toBeTruthy();
    await expect(active).toHaveAttribute("id", String(activeId));
    await expect(page).toHaveURL(url);
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(url + "&issue=4");
    await russianKey(page, "л", "KeyK");
    await expect(page).toHaveURL(url + "&issue=3");
    await expect(
      page.getByRole("heading", { name: "First child" }),
    ).toBeVisible();
    await page.keyboard.press("ArrowDown");
    await expect(page).toHaveURL(url + "&issue=4");
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(url);
    await expect(active).toContainText("Second child");
    await page.keyboard.press("ArrowUp");
    await expect(active).toContainText("First child");
    // The keys act on one row, so the focus ring marks that row.
    await expect(list).toHaveCSS("outline-style", "none");
    await expect(active).toHaveCSS("outline-style", "solid");
  });
});

test("drilling into children and back up follows the breadcrumbs", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("create", "--title", "Branch", "--parent", "2");
    demo.cli("create", "--title", "Leaf", "--parent", "3");
    await page.goto(demo.url + "/tree/2");
    const active = page
      .getByRole("listbox")
      .getByRole("option", { selected: true });
    await expect(active).toContainText("Branch");
    await russianKey(page, "д", "KeyL");
    await expect(page).toHaveURL(demo.url + "/tree/3");
    await expect(active).toContainText("Leaf");
    await expect(page.getByRole("listbox")).toBeFocused();
    await page.keyboard.press("Backspace");
    await expect(active).toContainText("Branch");
    await page.keyboard.press("ArrowRight");
    await expect(active).toContainText("Leaf");
    await russianKey(page, "х", "BracketLeft");
    await expect(active).toContainText("Branch");
    await page.keyboard.press("Backspace");
    await expect(page).toHaveURL(demo.url);
  });
});

test("an Issue opened outside the filtered list can lead into its children", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("create", "--title", "Child", "--parent", "2");
    await page.goto(demo.url + "?q=absent&issue=2");
    await expect(
      page.getByRole("heading", { name: "Publish the first build" }),
    ).toBeVisible();
    await page.keyboard.press("l");
    await expect(page).toHaveURL(demo.url + "/tree/2");
    await expect(
      page.getByRole("listbox").getByRole("option", { selected: true }),
    ).toContainText("Child");
  });
});

test("search and shortcut help take priority over the open panel", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    const url = demo.url + "?issue=2";
    await page.goto(url);
    const input = page.getByRole("searchbox");
    await expect(input).toHaveAttribute("title", "Focus search (/)");
    await russianKey(page, ".", "Slash");
    await expect(input).toBeFocused();
    await input.pressSequentially("jkl/?[");
    await expect(input).toHaveValue("jkl/?[");
    await page.keyboard.press("Backspace");
    await expect(input).toHaveValue("jkl/?");
    await page.keyboard.press("Escape");
    await expect(input).toHaveValue("");
    await expect(page).toHaveURL(url);
    await expect(page.getByRole("listbox")).toBeFocused();

    await russianKey(page, ",", "Slash", true);
    const help = page.getByRole("dialog", { name: "Keyboard shortcuts" });
    await expect(help).toBeVisible();
    await expect(help.getByText("j / ↓")).toBeVisible();
    await expect(help.getByText("/", { exact: true })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(help).toBeHidden();
    await expect(page).toHaveURL(url);
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(demo.url);
  });
});

test("navigation skips collapsed groups and follows a live change to the active row", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    const list = page.getByRole("listbox");
    const active = list.getByRole("option", { selected: true });
    await expect(active).toContainText("Publish the first build");
    await page.keyboard.press("j");
    await expect(active).toContainText("Publish the first build");
    const closed = list
      .getByRole("group", { name: "Closed" })
      .locator("summary");
    await closed.press("Enter");
    await expect(list.getByRole("option")).toHaveCount(2);
    await page.keyboard.press("j");
    await expect(active).toContainText("Review the release notes");
    await closed.press("Enter");
    await expect(active).toContainText("Publish the first build");
    await page.keyboard.press("k");
    demo.cli("create", "--title", "New arrival");
    await expect(list.getByRole("option")).toHaveCount(2);
    await expect(active).toContainText("Publish the first build");
    demo.cli("close", "2");
    await expect(active).toContainText("New arrival");
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(demo.url + "?issue=3");
  });
});

test("a panel restored after search gained focus handles Escape first", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    const filtered = demo.url + "?q=Publish";
    await page.goto(filtered);
    const list = page.getByRole("listbox");
    await list.press("Enter");
    await expect(page).toHaveURL(filtered + "&issue=2");
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(filtered);
    await page.keyboard.press("/");
    const input = page.getByRole("searchbox");
    await expect(input).toBeFocused();
    await page.goBack();
    await expect(page).toHaveURL(filtered + "&issue=2");
    await expect(input).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(filtered);
    await expect(input).toHaveValue("Publish");
  });
});

test("shortcuts work from a checkbox and the numeric keypad can open an Issue", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    const checkbox = page.getByRole("checkbox", { name: "Hide closed" });
    await checkbox.press("Shift+Slash");
    const help = page.getByRole("dialog");
    await expect(help).toBeVisible();
    await page.keyboard.press("Escape");
    await checkbox.press("/");
    await expect(page.getByRole("searchbox")).toBeFocused();
    await page.keyboard.press("Escape");
    await page.keyboard.press("NumpadEnter");
    await expect(page).toHaveURL(demo.url + "?issue=2");
  });
});

test("help stays modal when history restores the panel behind it", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    await page.getByRole("listbox").press("Enter");
    await expect(page).toHaveURL(demo.url + "?issue=2");
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(demo.url);
    await page.keyboard.press("Shift+Slash");
    const help = page.getByRole("dialog");
    await expect(help).toBeVisible();
    await page.goBack();
    await expect(page).toHaveURL(demo.url + "?issue=2");
    await page.keyboard.press("Escape");
    await expect(help).toBeHidden();
    await expect(page).toHaveURL(demo.url + "?issue=2");
  });
});

test("help holds the page still under the wheel", async ({
  page,
  browserName,
}) => {
  test.skip(
    browserName === "webkit",
    "WebKit lets a dialog without overflow pass the scroll on",
  );
  await page.setViewportSize({ width: 1000, height: 320 });
  await withDemo(async (demo) => {
    // Enough rows for the page to scroll.
    for (let n = 1; n <= 12; n++)
      demo.cli("create", "--title", `Filler ${String(n)}`);
    await page.goto(demo.url);
    await expect(page.getByRole("listbox")).toBeVisible();
    // A wheel scrolls the page within the next frames, so read after two.
    const scrollY = () =>
      page.evaluate(async () => {
        for (let frame = 0; frame < 2; frame++)
          await new Promise(requestAnimationFrame);
        return window.scrollY;
      });
    await page.keyboard.press("Shift+Slash");
    const help = page.getByRole("dialog", { name: "Keyboard shortcuts" });
    await expect(help).toBeVisible();
    const box = await help.boundingBox();
    if (!box) throw new Error("help has no box");
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.wheel(0, 100);
    // The dialog is centred, so the top-left corner lies on the backdrop.
    await page.mouse.move(4, 4);
    await page.mouse.wheel(0, 100);
    expect(await scrollY()).toBe(0);

    await page.keyboard.press("Escape");
    await expect(help).toBeHidden();
    // The same wheel over the list scrolls the page once the help is gone.
    await page.mouse.move(500, 200);
    await page.mouse.wheel(0, 100);
    await expect.poll(scrollY).toBe(100);
  });
});

test("a click on the backdrop closes help", async ({ page }) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url + "?issue=2");
    await expect(page.getByRole("listbox")).toBeVisible();
    await page.keyboard.press("Shift+Slash");
    const help = page.getByRole("dialog", { name: "Keyboard shortcuts" });
    await expect(help).toBeVisible();
    await help.getByRole("heading").click();
    await expect(help).toBeVisible();
    // The dialog is centred, so the top-left corner lies on the backdrop.
    await page.mouse.click(4, 4);
    await expect(help).toBeHidden();
    // Escape now reaches the panel: the page knows the help has closed.
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(demo.url);
  });
});

test("search is visible when invoked from a full-width panel", async ({
  page,
}) => {
  await page.setViewportSize({ width: 560, height: 800 });
  await withDemo(async (demo) => {
    await page.goto(demo.url + "?issue=2");
    const panel = page.getByRole("complementary", { name: "Issue details" });
    await expect(
      panel.getByRole("heading", { name: "Publish the first build" }),
    ).toBeVisible();
    await page.keyboard.press("/");
    const search = page.getByRole("searchbox");
    await expect(search).toBeFocused();
    await search.click({ trial: true, timeout: 3000 });
    await search.pressSequentially("Publish");
    await expect(page).toHaveURL(demo.url + "?q=Publish");
  });
});
