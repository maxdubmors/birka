import { expect, test } from "@playwright/test";
import { Database } from "bun:sqlite";
import { join } from "node:path";
import { withDemo } from "../../scripts/demo";

test("the embedded UI follows CLI writes and catches up after reconnection", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    await expect(page.getByRole("heading", { name: "Demo" })).toBeVisible();
    const script = await page
      .locator('script[type="module"]')
      .getAttribute("src");
    if (!script) throw new Error("Missing embedded entry point");
    const asset = await page.request.get(new URL(script, demo.url).href);
    expect(asset.status()).toBe(200);
    expect(asset.headers()["cache-control"]).toBe(
      "immutable, max-age=31536000",
    );
    await expect(
      page.getByRole("row", { name: "#1 Review the release notes Closed" }),
    ).toBeVisible();
    demo.cli("create", "--title", "Written while watching");
    await expect(
      page.getByRole("row", { name: "#3 Written while watching Open" }),
    ).toBeVisible();

    await demo.stop();
    await expect(page.getByRole("status")).toHaveText("Offline");
    demo.cli("edit", "3", "--title", "Updated while offline");
    await demo.restart();
    await expect(
      page.getByRole("row", { name: "#3 Updated while offline Open" }),
    ).toBeVisible({ timeout: 12_000 });
    await expect(page.getByRole("status")).toHaveCount(0);
    demo.cli("project", "rename", "Demo", "Renamed");
    await expect(page.getByRole("status")).toHaveText("Project not found.");
    await expect(page.getByRole("table")).toHaveCount(0);
  });
});

test("a schema upgrade leaves the restart notice on screen", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    await page.goto(demo.url);
    await expect(page.getByRole("heading", { name: "Demo" })).toBeVisible();
    const db = new Database(join(demo.dataDir, "birka.db"));
    try {
      db.run("PRAGMA user_version = 999");
    } finally {
      db.close();
    }
    await expect(page.getByRole("status")).toHaveText(
      "The Store schema changed. Restart birka serve.",
    );
  });
});
