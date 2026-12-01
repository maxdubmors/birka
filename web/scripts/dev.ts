// Vite with HMR in front of one `birka serve` per fixture (scripts/fixtures.ts).
// The dev-only switch at the bottom of the page (src/DevData.vue) stores its
// choice in the `birka-data` cookie, and /api goes to that fixture's Store, so
// the UI reads every fixture through the same API as real data.
import { request } from "node:http";
import { createServer, type Plugin } from "vite";
import { withDemo } from "./demo";
import { fixtures, type FixtureName } from "./fixtures";

const origins = new Map<string, URL>();

const fixtureApi: Plugin = {
  name: "birka-fixture-api",
  configureServer(server) {
    server.middlewares.use("/api", (incoming, outgoing) => {
      const chosen = /(?:^|;\s*)birka-data=([^;]*)/.exec(
        incoming.headers.cookie ?? "",
      )?.[1];
      const origin = origins.get(chosen ?? "") ?? origins.get("demo");
      if (!origin) {
        outgoing.statusCode = 502;
        outgoing.end();
        return;
      }
      // Connect strips the mount path from url; `birka serve` checks Host.
      const upstream = request(
        {
          host: origin.hostname,
          port: origin.port,
          method: incoming.method,
          path: "/api" + (incoming.url ?? ""),
          headers: { ...incoming.headers, host: origin.host },
        },
        (reply) => {
          outgoing.writeHead(reply.statusCode ?? 502, reply.headers);
          reply.pipe(outgoing);
        },
      );
      upstream.on("error", () => {
        if (!outgoing.headersSent) outgoing.statusCode = 502;
        outgoing.end();
      });
      // The event stream never ends on its own.
      outgoing.on("close", () => upstream.destroy());
      incoming.pipe(upstream);
    });
  },
};

async function serveVite() {
  const vite = await createServer({ plugins: [fixtureApi] });
  try {
    await vite.listen();
    vite.printUrls();
    await new Promise<void>((resolve) => {
      process.once("SIGINT", resolve);
      process.once("SIGTERM", resolve);
    });
  } finally {
    await vite.close();
  }
}

async function serveFixtures(names: FixtureName[]): Promise<void> {
  const [name, ...rest] = names;
  if (!name) return serveVite();
  await withDemo(
    async (demo) => {
      origins.set(name, new URL(new URL(demo.url).origin));
      await serveFixtures(rest);
    },
    undefined,
    fixtures[name],
  );
}

await serveFixtures(Object.keys(fixtures) as FixtureName[]);
