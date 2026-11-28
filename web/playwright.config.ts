import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./tests/e2e",
  globalSetup: "./scripts/fresh.ts",
  retries: 0,
  projects: [
    { name: "chromium", use: { browserName: "chromium" } },
    ...(process.env.BIRKA_NIGHTLY === "1"
      ? [{ name: "webkit", use: { browserName: "webkit" as const } }]
      : []),
  ],
});
