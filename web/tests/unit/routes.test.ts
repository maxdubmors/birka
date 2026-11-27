import { expect, test } from "bun:test";
import { createMemoryHistory, createRouter } from "vue-router";
import {
  listUrl,
  parseRoute,
  projectPath,
  treePath,
  routes,
} from "../../src/routes";

const router = createRouter({ history: createMemoryHistory(), routes });
const parse = (url: string) => parseRoute(router.resolve(url));

test("bookmarks resolve to a Project and list independently of the selected Issue", () => {
  expect(listUrl(parse("/p/api?issue=17"))).toBe("/api/list?project=api");
  expect(listUrl(parse("/p/api/loose"))).toBe(
    "/api/list?project=api&loose=true",
  );
  expect(listUrl(parse("/p/assets/tree/42?issue=15"))).toBe(
    "/api/list?project=assets&tree=42",
  );
  expect(listUrl(parse("/p/assets/15"))).toBe(
    "/api/list?project=assets&around=15",
  );
  expect(parse("/").kind).toBe("home");
  for (const path of [
    "/p/P/tree/0",
    "/p/P/-1",
    "/p/P/tree/1.2",
    "/p/P/9223372036854775808",
  ]) {
    expect(parse(path).kind).toBe("invalid");
  }
});

test("dot Project names survive URL normalization and legacy launch URLs", () => {
  for (const name of [".", ".."]) {
    const url = new URL(projectPath(name) + "/tree/3", "http://localhost");
    expect(parse(url.pathname)).toEqual({
      kind: "tree",
      project: name,
      number: "3",
    });
    expect(parse("/?project=" + name)).toEqual({ kind: "home", project: name });
  }
});

test("Issue links retain every digit of a SQLite number", () => {
  const path = treePath("Demo", "9007199254740993");
  expect(path).toBe("/p/Demo/tree/9007199254740993");
  expect(listUrl(parse(path))).toBe(
    "/api/list?project=Demo&tree=9007199254740993",
  );
});
