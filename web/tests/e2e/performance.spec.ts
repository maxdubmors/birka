import { expect, test } from "@playwright/test";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { withDemo } from "../../scripts/demo";

test("renders all 2,000 open Issues within the navigation budget", async ({
  page,
}) => {
  await withDemo(async (demo) => {
    demo.cli("project", "unbind");
    demo.cli("init", "Large");
    const count = 2000;
    const issues = Array.from({ length: count }, (_, i) => {
      const key = String(i + 1);
      return {
        ref: key,
        title: "Issue " + key,
        state: "open",
        body: "",
        author: "tester",
        created_at: "2025-01-01T00:00:00Z",
        labels: [],
        blocked_by: [],
        comments: [],
        refs: [{ system: "source", key }],
      };
    });
    const snapshot = join(demo.dataDir, "issues.json");
    writeFileSync(
      snapshot,
      JSON.stringify({ version: 1, source: "source", labels: [], issues }),
    );
    demo.cli("import", snapshot);

    const budget = 3000;
    await page.goto(new URL("/p/Large", demo.url).href);
    const rows = page.getByRole("listbox").getByRole("option");
    await rows.nth(count - 1).waitFor({ state: "visible", timeout: budget });
    // Frame timestamps start at navigation. Allow a paint with the last row laid out.
    const elapsed = await page.evaluate(
      () =>
        new Promise<number>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve)),
        ),
    );
    console.info("2,000 open Issues rendered in", Math.round(elapsed), "ms");
    expect(elapsed).toBeLessThan(budget);
    await expect(rows).toHaveCount(count);
  });
});
