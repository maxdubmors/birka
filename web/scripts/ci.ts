import { $ } from "bun";
import { mkdtempSync, renameSync, rmdirSync } from "node:fs";
import { join } from "node:path";

await $`bun install --frozen-lockfile`;
await $`bun run fmt --check`;
await $`bun run lint`;
await $`bun run typecheck`;
await $`bun test`;
await $`bun run build`;
await $`cargo build --locked -p birka`;

// The browser must load its assets from the standalone binary.
const dist = "../crates/birka/web-dist";
const temp = mkdtempSync("../crates/birka/.bundle-smoke-");
const hidden = join(temp, "web-dist");
renameSync(dist, hidden);
try {
  await $`bun run e2e`;
} finally {
  renameSync(hidden, dist);
  rmdirSync(temp);
}
