import { expect, test } from "@playwright/test";
import { withDemo } from "../../scripts/demo";

test("the Issue panel follows CLI edits and comments without losing the list context", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("edit", "1", "--parent", "2");
    demo.cli(
      "create",
      "--parent",
      "2",
      "--title",
      "Verify package",
      "--ref",
      "scratch:.scratch/verify.md",
    );
    demo.cli("create", "--title", "Roll out", "--blocked-by", "2");
    demo.cli("label", "create", "Release");
    demo.cli("--actor", "builder", "claim", "2");
    demo.cli(
      "edit",
      "2",
      "--body",
      "Read **#1** then [verify](.scratch/verify.md). Keep `#1`.",
      "--add-label",
      "Release",
      "--add-blocked-by",
      "1",
    );
    const base =
      new URL(demo.url).origin + "/p/Demo/tree/2?q=build&label=Release";
    await page.goto(base + "&issue=2");
    const panel = page.getByRole("complementary", { name: "Issue details" });
    await expect(
      panel.getByRole("heading", { name: "Publish the first build" }),
    ).toBeVisible();
    await expect(
      panel.getByText("builder", { exact: true }).first(),
    ).toBeVisible();
    const children = panel.getByRole("region", { name: "Children" });
    await expect(children).toContainText("1/2");
    await expect(
      children.getByRole("listitem").filter({ hasText: "Verify package" }),
    ).toContainText("Frontier");
    await expect(
      panel.getByRole("region", { name: "Blocks", exact: true }),
    ).toContainText("Roll out");
    await expect(
      panel.getByRole("region", { name: "Blocked by" }),
    ).toContainText("Review the release notes");
    const closed = panel.getByRole("link", { name: "#1", exact: true });
    await expect(closed).toHaveAttribute("title", "Review the release notes");
    await expect(closed.locator("del")).toHaveText("#1");
    await panel.getByRole("link", { name: "verify", exact: true }).click();
    await expect(page).toHaveURL(base + "&issue=3");
    await expect(
      panel.getByRole("heading", { name: "Verify package" }),
    ).toBeVisible();
    await page.goBack();

    demo.cli(
      "--actor",
      "reviewer",
      "comment",
      "2",
      "--body",
      "See **notes** in #1.",
    );
    const feed = panel.getByRole("region", { name: "Activity" });
    await expect(
      feed
        .getByRole("listitem")
        .last()
        .locator("strong")
        .filter({ hasText: "notes" }),
    ).toBeVisible();
    demo.cli(
      "edit",
      "2",
      "--body",
      "Ready for **publication**",
      "--title",
      "Publish now",
    );
    await expect(
      panel.getByRole("heading", { name: "Publish now" }),
    ).toBeVisible();
    await expect(
      panel.locator("strong").filter({ hasText: "publication" }),
    ).toBeVisible();
    await expect(feed.getByRole("listitem").last()).toContainText("Revision 3");
    await feed.getByRole("link", { name: "#1", exact: true }).click();
    await expect(page).toHaveURL(base + "&issue=1");
    await expect(
      panel.getByRole("heading", { name: "Review the release notes" }),
    ).toBeVisible();
    await expect(panel).toContainText("Completed");
    await panel.getByRole("link", { name: "Close panel" }).click();
    await expect(page).toHaveURL(base);
    await expect(panel).toHaveCount(0);
    await expect(
      page.getByRole("heading", { name: "Publish now" }),
    ).toBeVisible();
  });
});

test("a missing Issue can appear live and a qualified link opens the other Project", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("project", "unbind");
    demo.cli("init", "Other");
    demo.cli("create", "--title", "Other notes");
    const origin = new URL(demo.url).origin;
    await page.goto(origin + "/p/Demo/loose?issue=3");
    const panel = page.getByRole("complementary", { name: "Issue details" });
    await expect(panel.getByRole("status")).toHaveText("Issue not found.");
    demo.cli(
      "--project",
      "Demo",
      "create",
      "--title",
      "References",
      "--body",
      "Other#1 and Missing#1",
    );
    await panel.getByRole("link", { name: "Other#1" }).click();
    await expect(page).toHaveURL(origin + "/p/Other?issue=1");
    await expect(
      panel.getByRole("heading", { name: "Other notes" }),
    ).toBeVisible();
  });
});

test("renaming an Actor updates existing Issue activity, assignments and filter choices", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    const id = "codex:thread-0123456789";
    const asActor = (...args: string[]) => demo.cli("--actor", id, ...args);
    asActor("create", "--title", "Review the parser");
    asActor("comment", "3", "--body", "Checked");
    demo.cli("edit", "3", "--assignee", id);
    asActor("whoami", "--display-name", "Parser review");
    await page.goto(new URL("/p/Demo?issue=3", demo.url).href);
    const panel = page.getByRole("complementary", { name: "Issue details" });
    const actors = panel.getByTitle(id + " (explicit)", { exact: true });
    await expect(actors.filter({ hasText: "Parser review" })).toHaveCount(5);
    const filter = page.getByRole("combobox", { name: "Assignee" });
    await expect(filter.locator(`option[value="${id}"]`)).toHaveText(
      "Parser review",
    );
    const row = page
      .getByRole("option")
      .filter({ hasText: "Review the parser" });
    await expect(row.getByTitle(id + " (explicit)")).toHaveText(
      "Parser review",
    );
    demo.cli("project", "unbind");
    demo.cli("init", "Other");
    asActor("whoami", "--display-name", "Final review");
    await expect(actors.filter({ hasText: "Final review" })).toHaveCount(5);
    await expect(row).toContainText("Final review");
    await expect(filter.locator(`option[value="${id}"]`)).toHaveText(
      "Final review",
    );
    await filter.selectOption(id);
    await expect(filter).toHaveAttribute("title", id + " (explicit)");
  });
});
