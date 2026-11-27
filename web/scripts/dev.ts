import { createServer } from "vite";
import { withDemo } from "./demo";

await withDemo(async (demo) => {
  process.env.BIRKA_SERVE_URL = new URL(demo.url).origin;
  const vite = await createServer();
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
});
