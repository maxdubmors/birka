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
