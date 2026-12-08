import { expect, test } from "@playwright/test";
import { Database } from "bun:sqlite";
import { join } from "node:path";
import { withDemo } from "../../scripts/demo";
import { basic } from "../../scripts/fixtures";

test("an archived Project opens from its binding and a bookmark and follows restoration live", async ({
  page,
}) => {
  await withDemo(
    async (demo) => {
      expect(new URL(demo.url).pathname).toBe("/p/Demo");
      await page.goto(demo.url);
      const projects = page.getByRole("navigation", { name: "Projects" });
      const link = projects.getByRole("link", { name: "Demo", exact: true });
      const archive = page
        .getByRole("navigation", { name: "Breadcrumb" })
        .getByText("В архиве", { exact: true });
      await expect(archive).toBeVisible();
      await expect(link).toHaveCount(0);
      await page.goto(new URL("/p/Demo?issue=2", demo.url).href);
      const panel = page.getByRole("complementary", { name: "Issue details" });
      await expect(
        panel.getByRole("heading", { name: "Publish the first build" }),
      ).toBeVisible();
      await expect(
        panel.getByRole("region", { name: "Activity" }).getByRole("listitem"),
      ).toHaveCount(1);
      await expect(archive).toBeVisible();
      await page.setViewportSize({ width: 560, height: 800 });
      await expect(panel.getByText("В архиве", { exact: true })).toBeVisible();
      demo.cli("project", "unarchive", "Demo");
      await expect(archive).toHaveCount(0);
      await expect(panel.getByText("В архиве", { exact: true })).toHaveCount(0);
      await expect(link).toBeVisible();
      demo.cli("project", "archive", "Demo");
      await expect(archive).toBeVisible();
      await expect(link).toHaveCount(0);
    },
    undefined,
    (cli, cwd) => {
      basic(cli, cwd);
      cli("project", "archive", "Demo");
    },
  );
});

test("the embedded UI follows CLI writes and catches up after reconnection", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    await expect(
      page.getByRole("heading", { name: "All issues" }),
    ).toBeVisible();
    const script = await page
      .locator('script[type="module"]')
      .getAttribute("src");
    if (!script) throw new Error("Missing embedded entry point");
    const asset = await page.request.get(new URL(script, demo.url).href);
    expect(asset.status()).toBe(200);
    expect(asset.headers()["cache-control"]).toBe(
      "immutable, max-age=31536000",
    );
    const closed = page.getByRole("group", { name: "Closed" });
    await expect(closed.locator("summary")).toContainText("Closed (1)");
    await closed.locator("summary").click();
    await expect(closed.getByText("Review the release notes")).toBeVisible();
    demo.cli("create", "--title", "Written while watching");
    await expect(
      page
        .getByRole("group", { name: "Frontier" })
        .getByText("Written while watching"),
    ).toBeVisible();

    await demo.stop();
    await expect(page.getByRole("status")).toHaveText("Offline");
    demo.cli("edit", "3", "--title", "Updated while offline");
    await demo.restart();
    await expect(
      page
        .getByRole("group", { name: "Frontier" })
        .getByText("Updated while offline"),
    ).toBeVisible({ timeout: 12_000 });
    await expect(page.getByRole("status")).toHaveCount(0);
    demo.cli("project", "rename", "Demo", "Renamed");
    await expect(page.getByRole("status")).toHaveText("Project not found.");
    await expect(page.getByRole("group")).toHaveCount(0);
    await page
      .getByRole("navigation", { name: "Projects" })
      .getByRole("link", { name: "Renamed" })
      .click();
    await expect(
      page.getByRole("heading", { name: "All issues" }),
    ).toBeVisible();
  });
});

test("a schema upgrade leaves the restart notice on screen", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("edit", "1", "--parent", "2");
    await page.goto(demo.url);
    await expect(
      page.getByRole("heading", { name: "All issues" }),
    ).toBeVisible();
    const db = new Database(join(demo.dataDir, "birka.db"));
    try {
      db.run("PRAGMA user_version = 999");
    } finally {
      db.close();
    }
    await expect(page.getByRole("status")).toHaveText(
      "The Store schema changed. Restart birka serve.",
    );
    await page.getByRole("link", { name: "Without parent" }).click();
    await expect(page.getByRole("group")).toHaveCount(0);
    await expect(page.getByRole("status")).toHaveText(
      "The Store schema changed. Restart birka serve.",
    );
  });
});

test("drill down and follow live changes to groups, ancestors and the sidebar", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("create", "--title", "Release");
    demo.cli("create", "--title", "Prepare build", "--parent", "3");
    demo.cli("edit", "1", "--parent", "4");
    demo.cli("edit", "2", "--parent", "3", "--add-blocked-by", "4");
    demo.cli("label", "create", "Release blocker");
    demo.cli("edit", "2", "--add-label", "Release blocker");
    await page.goto(demo.url);

    const trees = page.getByRole("navigation", { name: "Trees" });
    await trees.getByRole("link", { name: "Release", exact: true }).click();
    await expect(page).toHaveURL(/\/tree\/3$/);
    const blocked = page.getByRole("group", { name: "Blocked", exact: true });
    await expect(blocked.getByText("Release blocker")).toBeVisible();
    await expect(
      blocked.getByRole("link", { name: "Blocked by #4" }),
    ).toBeVisible();
    demo.cli("--actor", "builder", "claim", "2");
    const active = page.getByRole("navigation", { name: "Currently working" });
    await expect(active.getByTitle("builder")).toBeVisible();
    await expect(
      page
        .getByRole("group", { name: "In progress" })
        .getByText("Publish the first build"),
    ).toBeVisible();
    await active.getByRole("link").click();
    await expect(page).toHaveURL(/\/tree\/3\?issue=2$/);

    await page
      .getByRole("link", { name: "Children of Prepare build: 1/1 closed" })
      .click();
    await expect(page).toHaveURL(/\/tree\/4$/);
    const crumbs = page.getByRole("navigation", { name: "Breadcrumb" });
    await expect(crumbs.getByRole("link", { name: "Release" })).toBeVisible();
    const closed = page.getByRole("group", { name: "Closed" });
    await expect(closed.getByText("Review the release notes")).toBeHidden();
    await closed.locator("summary").click();
    await expect(closed.getByText("Review the release notes")).toBeVisible();

    demo.cli("create", "--title", "Next release");
    demo.cli("edit", "4", "--parent", "5");
    await expect(
      crumbs.getByRole("link", { name: "Next release" }),
    ).toBeVisible();
    await expect(
      crumbs.getByRole("link", { name: "Release", exact: true }),
    ).toHaveCount(0);
    await expect(
      trees.getByRole("link", { name: "Next release" }),
    ).toBeVisible();
    await expect(page).toHaveURL(/\/tree\/4$/);
    await crumbs.getByRole("link", { name: "Next release" }).click();
    await expect(page).toHaveURL(/\/tree\/5$/);

    demo.cli("close", "5");
    await expect(trees.getByRole("link", { name: "Next release" })).toHaveCount(
      0,
    );
    await expect(
      trees.getByRole("link", { name: "Release", exact: true }),
    ).toBeVisible();
    // The closed tree's own page keeps following writes without its sidebar link.
    demo.cli("create", "--title", "After close", "--parent", "5");
    await expect(page.getByText("After close")).toBeVisible();
    await expect(page).toHaveURL(/\/tree\/5$/);
  });
});

test("bookmarks open the right list after reload and flat views follow edits", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    const origin = new URL(demo.url).origin;
    demo.cli("create", "--title", "First child", "--parent", "2");
    demo.cli("create", "--title", "Loose notes");
    demo.cli("create", "--title", "Another loose issue");
    demo.cli("edit", "2", "--title", "Ship release");
    await page.goto(origin);
    await expect(page).toHaveURL(origin + "/p/Demo");
    const frontier = page.getByRole("group", { name: "Frontier" });
    await expect(frontier.getByRole("option")).toHaveCount(4);
    await expect(frontier.getByRole("option").first()).toContainText(
      "Ship release",
    );
    const latest = frontier.getByRole("option").first().locator("time");
    await expect(latest).toHaveText("now");
    await expect(latest).toHaveAttribute("datetime", /Z$/);
    await page.getByRole("link", { name: "Without parent" }).click();
    await expect(page).toHaveURL(origin + "/p/Demo/loose");
    await expect(frontier.getByRole("option")).toHaveCount(2);
    await expect(frontier.getByText("First child")).toHaveCount(0);
    await expect(frontier.getByText("Ship release")).toHaveCount(0);
    demo.cli("edit", "4", "--title", "Loose notes updated");
    await expect(frontier.getByRole("option").first()).toContainText(
      "Loose notes updated",
    );

    await page.goto(origin + "/p/Demo/3");
    await expect(page).toHaveURL(origin + "/p/Demo/tree/2?issue=3");
    await page.reload();
    await expect(
      page.getByRole("heading", { name: "Ship release" }),
    ).toBeVisible();
    await page.goto(origin + "/p/Demo/2");
    await expect(page).toHaveURL(origin + "/p/Demo?issue=2");
    await page.goto(origin + "/p/Demo/tree/3");
    await expect(page.getByText("This issue has no children.")).toBeVisible();
    await page.goto(origin + "/p/Demo/tree/99");
    await expect(page.getByRole("status")).toHaveText("Issue not found.");
  });
});

test("the root resolves the serve directory or the last updated Project on each visit", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    const origin = new URL(demo.url).origin;
    demo.cli("project", "unbind");
    demo.cli("init", "..");
    demo.cli("--project", "Demo", "edit", "2", "--title", "Newest change");
    await page.goto(origin);
    await expect(page).toHaveURL(origin + "/p/~..");
    // A reused listener prints the launch URL. The page must accept it as is:
    // a redirect would mean the CLI and the router spell the path differently.
    const { url: launch } = JSON.parse(
      demo.cli("serve", "--port", new URL(origin).port, "--json"),
    ) as { url: string };
    expect(launch).toBe(origin + "/p/~..");
    // The router rewrites the initial URL in place, so repeats are expected.
    const visited = new Set<string>();
    page.on("framenavigated", (frame) => {
      if (frame === page.mainFrame()) visited.add(frame.url());
    });
    await page.goto(launch);
    await expect(
      page.getByRole("heading", { name: "All issues" }),
    ).toBeVisible();
    expect([...visited]).toEqual([launch]);
    const projects = page.getByRole("navigation", { name: "Projects" });
    await expect(
      projects.getByRole("link", { name: "..", exact: true }),
    ).toBeVisible();
    await expect(projects.getByRole("link", { name: "Demo" })).toBeVisible();
    demo.cli("project", "unbind");
    await page.goto(origin);
    await expect(page).toHaveURL(origin + "/p/Demo");
  });
});

test("the UI renders in the system font without bundled faces", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    await expect(
      page.getByRole("heading", { name: "All issues" }),
    ).toBeVisible();
    const font = await page.evaluate(() => ({
      family: getComputedStyle(document.body).fontFamily,
      faces: document.fonts.size,
    }));
    expect(font.family).toMatch(/^ui-sans-serif, -apple-system,/);
    expect(font.faces).toBe(0);
  });
});
