import type { RouteLocationResolved, RouteRecordRaw } from "vue-router";

const component = () => import("./IssueListPage.vue");
export const routes: RouteRecordRaw[] = [
  { path: "/", name: "home", component },
  { path: "/p/:project", name: "all", component },
  { path: "/p/:project/loose", name: "loose", component },
  { path: "/p/:project/tree/:n(\\d+)", name: "tree", component },
  { path: "/p/:project/:n(\\d+)", name: "around", component },
  { path: "/p/:project/:rest(.*)*", name: "invalid", component },
  { path: "/:rest(.*)*", name: "unknown", component },
];

type Page =
  | { kind: "home"; project?: undefined }
  | { kind: "invalid"; project?: string }
  | { kind: "loose" | "all"; project: string }
  | { kind: "tree" | "around"; project: string; number: string };

// Browsers normalize even percent-encoded dot segments. A tilde is outside
// the Project name alphabet, so these two escaped segments round-trip.
// `birka serve` prints launch URLs with the same escape.
const dotNames = new Set([".", ".."]);

export function projectPath(project: string) {
  const segment = dotNames.has(project) ? "~" + project : project;
  return "/p/" + encodeURIComponent(segment);
}

export function loosePath(project: string) {
  return projectPath(project) + "/loose";
}

export function treePath(project: string, number: string) {
  return projectPath(project) + "/tree/" + number;
}

export function selectIssue(
  route: Pick<RouteLocationResolved, "path" | "query" | "hash">,
  issue?: string,
) {
  return {
    path: route.path,
    query: { ...route.query, issue },
    hash: route.hash,
  };
}

function issueNumber(value: unknown) {
  if (typeof value !== "string" || !/^\d+$/.test(value)) return undefined;
  const number = value.replace(/^0+/, "");
  if (
    number &&
    (number.length < 19 ||
      (number.length === 19 && number <= "9223372036854775807"))
  )
    return number;
  return undefined;
}

export function panelUrl(page: Page, selection: unknown) {
  const issue = issueNumber(selection);
  if (
    !issue ||
    page.kind === "home" ||
    page.kind === "invalid" ||
    page.kind === "around"
  )
    return undefined;
  return (
    "/api/panel?" +
    new URLSearchParams({ project: page.project, issue }).toString()
  );
}

export function parseRoute(
  route: Pick<RouteLocationResolved, "name" | "params" | "query">,
): Page {
  if (route.name === "home") return { kind: "home" };
  const segment = route.params.project;
  if (typeof segment !== "string") return { kind: "invalid" };
  const unescaped = segment.slice(1);
  const project =
    segment.startsWith("~") && dotNames.has(unescaped) ? unescaped : segment;
  if (route.name === "all" || route.name === "loose")
    return { kind: route.name, project };
  const number = issueNumber(route.params.n);
  if ((route.name === "tree" || route.name === "around") && number) {
    return { kind: route.name, project, number };
  }
  return { kind: "invalid", project };
}

export function sidebarUrl(page: Page) {
  return page.project === undefined
    ? "/api/sidebar"
    : "/api/sidebar?" +
        new URLSearchParams({ project: page.project }).toString();
}

export function listUrl(page: Page) {
  if (page.kind === "home" || page.kind === "invalid") return undefined;
  const query = new URLSearchParams({ project: page.project });
  if (page.kind === "tree" || page.kind === "around")
    query.set(page.kind, page.number);
  if (page.kind === "loose") query.set("loose", "true");
  return "/api/list?" + query.toString();
}
