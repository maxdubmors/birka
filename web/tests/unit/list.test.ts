import { expect, test } from "bun:test";
import { createViewLoader, type Snapshot } from "../../src/list";

test("an older response cannot replace the displayed list or its validator", async () => {
  const shown: Snapshot[] = [];
  const replies: ((response: Response) => void)[] = [];
  const validators: (string | null)[] = [];
  const load = createViewLoader(
    "/api/list?project=Demo",
    (view) => shown.push(view),
    (_url, init) => {
      validators.push(new Headers(init.headers).get("If-None-Match"));
      return new Promise<Response>((resolve) => replies.push(resolve));
    },
  );
  const signal = new AbortController().signal;
  const earlier = load(signal);
  const later = load(signal);
  const reply = (seq: number) =>
    Response.json(
      {
        seq,
        project: "Demo",
        groups: [],
        breadcrumbs: [],
        kind: "groups",
      },
      {
        headers: { ETag: `"${String(seq)}"` },
      },
    );
  replies[1]?.(reply(7));
  await later;
  replies[0]?.(reply(4));
  await earlier;
  const revalidate = load(signal);
  replies[2]?.(new Response(null, { status: 304 }));
  await revalidate;
  expect(shown.map((view) => view.seq)).toEqual([7]);
  expect(validators).toEqual([null, null, '"7"']);
});

test("a replacement Store can start at a lower sequence and a missing Project clears its rows", async () => {
  const shown: [number, boolean][] = [];
  const reply = (store: string, seq: number, status = 200) =>
    Response.json(
      {
        seq,
        project: status === 404 ? null : "Demo",
        groups: [],
        breadcrumbs: [],
        kind: "groups",
      },
      { status, headers: { "birka-store": store } },
    );
  const replies = [
    reply("first", 100),
    reply("second", 1),
    reply("second", 2, 404),
    reply("second", 1),
  ];
  const load = createViewLoader(
    "/api/list?project=Demo",
    (view, missing) => shown.push([view.seq, missing]),
    () => Promise.resolve(replies.shift() ?? Response.error()),
  );
  const signal = new AbortController().signal;
  for (let i = 0; i < 4; i++) await load(signal);
  expect(shown).toEqual([
    [100, false],
    [1, false],
    [2, true],
  ]);
});
