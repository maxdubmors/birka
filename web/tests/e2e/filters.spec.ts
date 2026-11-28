import { expect, test } from "@playwright/test";
import { withDemo } from "../../scripts/demo";

test("search stays in the current list until expanded to the Project", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli(
      "create",
      "--title",
      "Manual",
      "--parent",
      "2",
      "--body",
      "Die Straße",
    );
    demo.cli("create", "--title", "Straße map");
    demo.cli("create", "--title", "Unrelated", "--parent", "2");
    await page.goto(demo.url + "/tree/2");
    const input = page.getByRole("searchbox", { name: "Search issues" });
    await input.pressSequentially("STRASSE");
    await expect(page).toHaveURL(demo.url + "/tree/2?q=STRASSE");
    const rows = page.getByRole("listbox").getByRole("option");
    await expect(rows).toHaveText([/Manual/]);
    await expect(input).toBeFocused();
    await page.getByRole("link", { name: "Search entire project" }).click();
    await expect(page).toHaveURL(demo.url + "?q=STRASSE");
    await expect(rows).toHaveText([/Straße map/, /Manual/]);
    await page.goBack();
    await expect(input).toHaveValue("STRASSE");
    await expect(rows).toHaveText([/Manual/]);
    demo.cli("edit", "5", "--body", "Straße");
    await expect(rows).toHaveText([/Manual/, /Unrelated/]);
    await input.fill("absent");
    await expect(page.getByText("No matching issues.")).toBeVisible();
    await expect(
      page.getByRole("link", { name: "Search entire project" }),
    ).toBeVisible();
  });
});

test("typing a bare or prefixed number opens its panel over the current list", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    for (let n = 3; n <= 12; n++)
      demo.cli("create", "--title", "Milestone " + String(n));
    await page.goto(demo.url + "/tree/2?assignee=");
    const input = page.getByRole("searchbox", { name: "Search issues" });
    const panel = page.getByRole("complementary", { name: "Issue details" });
    for (const text of ["12", "#12"]) {
      await input.pressSequentially(text);
      await expect(page).toHaveURL(demo.url + "/tree/2?assignee=&issue=12");
      await expect(
        panel.getByRole("heading", { name: "Milestone 12" }),
      ).toBeVisible();
      await panel.getByRole("link", { name: "Close panel" }).click();
      await expect(input).toHaveValue("");
    }
  });
});

test("label intersections and assignee choices round-trip through a bookmark", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    for (const name of ["Docs", "Web & UI"]) demo.cli("label", "create", name);
    demo.cli(
      "create",
      "--title",
      "Ship guide",
      "--label",
      "Docs",
      "--label",
      "Web & UI",
    );
    demo.cli(
      "create",
      "--title",
      "Ship preview",
      "--label",
      "Docs",
      "--label",
      "Web & UI",
    );
    demo.cli("create", "--title", "Ship article", "--label", "Docs");
    demo.cli("--actor", "Unassigned", "claim", "4");
    await page.goto(demo.url + "/loose?q=Ship");
    const labels = page.getByRole("button", { name: "Labels", exact: true });
    await labels.click();
    await page.getByRole("menuitemcheckbox", { name: "Docs" }).click();
    await page.getByRole("menuitemcheckbox", { name: "Web & UI" }).click();
    await page.keyboard.press("Escape");
    const rows = page.getByRole("listbox").getByRole("option");
    await expect(rows).toHaveText([/Ship guide/, /Ship preview/]);
    const assignee = page.getByRole("combobox", { name: "Assignee" });
    await expect(
      assignee.locator('optgroup[label="Actors"] option[value="Unassigned"]'),
    ).toHaveAttribute("title", "Unassigned");
    await assignee.selectOption({ value: "Unassigned" });
    await expect(rows).toHaveText([/Ship preview/]);
    const bookmark = new URL(page.url());
    expect(bookmark.searchParams.getAll("label")).toEqual(["Docs", "Web & UI"]);
    expect(bookmark.searchParams.get("q")).toBe("Ship");
    expect(bookmark.searchParams.get("assignee")).toBe("Unassigned");
    await page.reload();
    await expect(rows).toHaveText([/Ship preview/]);
    await expect(assignee).toHaveValue("Unassigned");
    await labels.click();
    await expect(
      page.getByRole("menuitemcheckbox", { name: "Web & UI" }),
    ).toBeChecked();
    await page.keyboard.press("Escape");
    await assignee.selectOption({ value: "" });
    await expect(rows).toHaveText([/Ship guide/]);
    expect(new URL(page.url()).searchParams.get("assignee")).toBe("");
    await page.getByRole("link", { name: "Search entire project" }).click();
    await expect(page).toHaveURL(
      (url) =>
        url.pathname === "/p/Demo" &&
        url.searchParams.getAll("label").length === 2 &&
        url.searchParams.get("assignee") === "",
    );
    await expect(rows).toHaveText([/Ship guide/]);
    demo.cli("label", "delete", "Docs", "--yes");
    await expect(page.getByText("No matching issues.")).toBeVisible();
    await labels.click();
    await page.getByRole("menuitemcheckbox", { name: "Docs" }).click();
    await expect(rows).toHaveText([/Ship guide/]);
  });
});

test("assignee bookmarks preserve literal names and former session names", async ({
  page,
}) => {
  await withDemo(
    async (demo) => {
      demo.cli("claim", "2");
      demo.cli("create", "--title", "Follow up");
      demo.cli("--actor", "null", "claim", "3");
      await page.goto(demo.url + "?assignee=null");
      const rows = page.getByRole("listbox").getByRole("option");
      const assignee = page.getByRole("combobox", { name: "Assignee" });
      const selected = assignee.locator("option:checked");
      await expect(rows).toHaveText([/Follow up/]);
      await expect(selected).toHaveText("null");
      await assignee.selectOption({ label: "Any assignee" });
      await expect(page).toHaveURL(demo.url);
      const full = "codex:session-0123456789";
      await assignee.selectOption({ label: "codex:23456789" });
      await expect(page).toHaveURL(
        (url) => url.searchParams.get("assignee") === full,
      );
      await expect(rows).toHaveText([/Publish the first build/]);
      demo.cli("edit", "2", "--no-assignee");
      await expect(page.getByText("No matching issues.")).toBeVisible();
      await page.reload();
      await expect(selected).toHaveText("codex:23456789");
      await expect(assignee).toHaveAttribute("title", full);
      await expect(assignee).toHaveValue(full);
    },
    { CODEX_THREAD_ID: "session-0123456789" },
  );
});

test("hiding closed issues persists across reloads and leaves the bookmark shareable", async ({
  page,
  browser,
}) => {
  await withDemo(async (demo) => {
    const url = demo.url + "/loose?q=release";
    await page.goto(url);
    const closed = page.getByRole("group", { name: "Closed", exact: true });
    const toggle = page.getByRole("checkbox", { name: "Hide closed" });
    await expect(closed.locator("summary")).toContainText("Closed (1)");
    await expect(closed.getByText("Review the release notes")).toBeHidden();
    await toggle.check();
    await expect(closed).toHaveCount(0);
    await expect(page).toHaveURL(url);
    await page.reload();
    await expect(toggle).toBeChecked();
    await expect(page.getByText("No matching issues.")).toBeVisible();
    const fresh = await browser.newPage();
    try {
      await fresh.goto(url);
      await expect(fresh.getByRole("group", { name: "Closed" })).toBeVisible();
      await expect(
        fresh.getByRole("checkbox", { name: "Hide closed" }),
      ).not.toBeChecked();
    } finally {
      await fresh.close();
    }
    await toggle.uncheck();
    await expect(closed).toBeVisible();
    await expect(page).toHaveURL(url);
  });
});

test("a bookmark selects the canonical Label once and follows a case-only rename", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("label", "create", "Straße");
    demo.cli("edit", "2", "--add-label", "Straße");
    const url = demo.url + "?label=STRASSE&label=Stra%C3%9Fe";
    await page.goto(url);
    const menu = page.getByRole("button", { name: "Labels" });
    await menu.click();
    const choices = page.getByRole("menuitemcheckbox");
    await expect(choices).toHaveCount(1);
    await expect(choices).toHaveAccessibleName("Straße");
    await expect(choices).toBeChecked();
    demo.cli("label", "edit", "Straße", "--name", "strasse");
    await expect(choices).toHaveAccessibleName("strasse");
    await expect(choices).toBeChecked();
    await expect(page).toHaveURL(url);
    await choices.click();
    await expect(page).toHaveURL(demo.url);
    await expect(page.getByRole("group", { name: "Closed" })).toBeVisible();
  });
});
