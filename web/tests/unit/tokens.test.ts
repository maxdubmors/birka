import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const src = fileURLToPath(new URL("../../src", import.meta.url));
const styles = readdirSync(src, { recursive: true, encoding: "utf8" })
  .filter((name) => /\.(css|vue)$/.test(name))
  .map((name) => readFileSync(join(src, name), "utf8"))
  .join("\n");

test("every custom property declared in web/src is read", () => {
  const declared = new Set(
    // A declaration opens a line or follows "{" or ";", unlike a BEM selector such as .row--active:hover.
    Array.from(
      styles.matchAll(/(?:^|[{;])\s*(--[\w-]+)\s*:/gm),
      (match) => match[1],
    ),
  );
  const read = new Set(
    Array.from(styles.matchAll(/var\(\s*(--[\w-]+)/g), (match) => match[1]),
  );
  expect([...declared].filter((name) => !read.has(name))).toEqual([]);
});
