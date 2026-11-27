import { expect, test } from "bun:test";
import { createMemoryHistory, createRouter } from "vue-router";
import {
  listFilters,
  listUrl,
  panelUrl,
  parseRoute,
  projectPath,
  treePath,
  routes,
  searchIssueNumber,
} from "../../src/routes";

const router = createRouter({ history: createMemoryHistory(), routes });
const parse = (url: string) => parseRoute(router.resolve(url));

test("list bookmarks decode repeated labels and distinguish an empty assignee from a missing one", () => {
  const route = router.resolve(
    "/p/Demo/tree/3?q=50%25&q=second&label=A%2BB&label=R%26D&label=A%2BB&assignee=&issue=42",
  );
  const filters = listFilters(route.query);
  expect(filters).toEqual({ q: "50%", labels: ["A+B", "R&D"], assignee: "" });
  expect(listUrl(parseRoute(route), filters, true)).toBe(
    "/api/list?project=Demo&tree=3&q=50%25&label=A%2BB&label=R%26D&assignee=&open=true",
  );
  expect(listFilters({}).assignee).toBeUndefined();
  expect(listFilters({ assignee: null }).assignee).toBe("");
  expect(listFilters({ assignee: "none" }).assignee).toBe("none");
  expect(listUrl(parse("/p/Demo/42"), filters, true)).toBe(
    "/api/list?project=Demo&around=42",
  );
});

test("search recognizes only positive Issue numbers in SQLite's exact range", () => {
  expect(searchIssueNumber(" #00042 ")).toBe("42");
  expect(searchIssueNumber("9223372036854775807")).toBe("9223372036854775807");
  for (const text of ["#0", "1.2", "#42 notes", "-1", "9223372036854775808"]) {
    expect(searchIssueNumber(text)).toBeUndefined();
  }
});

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

test("dot Project names survive URL normalization", () => {
  for (const name of [".", ".."]) {
    const url = new URL(projectPath(name) + "/tree/3", "http://localhost");
    expect(parse(url.pathname)).toEqual({
      kind: "tree",
      project: name,
      number: "3",
    });
  }
});

test("Issue links retain every digit of a SQLite number", () => {
  const path = treePath("Demo", "9007199254740993");
  expect(path).toBe("/p/Demo/tree/9007199254740993");
  expect(listUrl(parse(path))).toBe(
    "/api/list?project=Demo&tree=9007199254740993",
  );
});

test("the panel only fetches valid issue selections in a list context", () => {
  const panel = (address: string) => {
    const route = router.resolve(address);
    return panelUrl(parseRoute(route), route.query.issue);
  };
  expect(panel("/p/Demo/tree/3?q=query&issue=09007199254740993")).toBe(
    "/api/panel?project=Demo&issue=9007199254740993",
  );
  for (const query of [
    "",
    "?issue",
    "?issue=0",
    "?issue=1.5",
    "?issue=9223372036854775808",
    "?issue=1&issue=2",
  ]) {
    expect(panel("/p/Demo/loose" + query)).toBeUndefined();
  }
  expect(panel("/p/Demo/4?issue=1")).toBeUndefined();
});
