import { existsSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { binaryPath } from "./demo";

const root = fileURLToPath(new URL("../..", import.meta.url));
const dist = join(root, "crates/birka/web-dist");

function newest(paths: string[]): { path: string; time: number } {
  let latest = { path: "", time: 0 };
  for (const path of paths) {
    if (!existsSync(path)) continue;
    const stat = statSync(path);
    const found = stat.isDirectory()
      ? newest(readdirSync(path).map((name) => join(path, name)))
      : { path, time: stat.mtimeMs };
    if (found.time > latest.time) latest = found;
  }
  return latest;
}

function stale(output: string, inputs: string[], command: string) {
  const input = newest(inputs);
  const built = statSync(output).mtimeMs;
  if (input.time <= built) return undefined;
  return `${relative(root, output)} is older than ${relative(root, input.path)}. Run: ${command}`;
}

/**
 * Throws when the browser would test an outdated UI or API: the binary embeds
 * `web-dist` at build time, and neither Playwright nor this script rebuilds it.
 */
export function checkFreshBuild() {
  const problems: (string | undefined)[] = [];
  // `bun run ci` hides the bundle while e2e runs, right after building both.
  if (existsSync(join(dist, "index.html")))
    problems.push(
      stale(
        join(dist, "index.html"),
        [join(root, "web/src"), join(root, "web/index.html")],
        "bun run build",
      ),
    );
  // An explicit BIRKA_BIN (a base build, say) is the caller's choice.
  if (!process.env.BIRKA_BIN) {
    const binary = binaryPath();
    if (!existsSync(binary))
      problems.push(`${binary} is missing. Run: cargo build --locked -p birka`);
    else
      problems.push(
        stale(
          binary,
          [
            join(root, "crates/birka/src"),
            join(root, "crates/birka/build.rs"),
            join(root, "crates/birka-core/src"),
            ...(existsSync(join(dist, "index.html")) ? [dist] : []),
          ],
          "cargo build --locked -p birka",
        ),
      );
  }
  const found = problems.filter(Boolean);
  if (found.length) throw new Error(found.join("\n"));
}

// Playwright's globalSetup.
export default checkFreshBuild;
