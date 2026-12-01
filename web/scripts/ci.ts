import { $ } from "bun";
import { mkdtempSync, readFileSync, renameSync, rmdirSync } from "node:fs";
import { join } from "node:path";

await $`bun install --frozen-lockfile`;
await $`bun run fmt --check`;
await $`bun run lint`;
await $`bun run typecheck`;
await $`bun test`;
const checksums = "../crates/birka/web-ui.sha256";
const expected = readFileSync(checksums, "utf8");
await $`bun run build`;
if (readFileSync(checksums, "utf8") !== expected)
  throw new Error(
    "The web bundle changed. Include the updated crates/birka/web-ui.sha256. " +
      "A local build made before your last edit also trips this check: run bun run ci again.",
  );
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
