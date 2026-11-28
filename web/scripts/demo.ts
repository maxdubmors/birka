import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

export function binaryPath(): string {
  if (process.env.BIRKA_BIN) return process.env.BIRKA_BIN;
  const metadata = execFileSync(
    "cargo",
    ["metadata", "--locked", "--no-deps", "--format-version", "1"],
    { encoding: "utf8" },
  );
  const { target_directory } = JSON.parse(metadata) as {
    target_directory: string;
  };
  return join(target_directory, "debug", "birka");
}

async function serve(
  binary: string,
  cwd: string,
  env: NodeJS.ProcessEnv,
  port: string,
  timeout: number,
) {
  const child = spawn(binary, ["serve", "--port", port], {
    cwd,
    env,
    stdio: ["ignore", "pipe", "inherit"],
  });
  const exited = new Promise<void>((resolve, reject) => {
    child.once("error", reject);
    child.once("exit", () => {
      resolve();
    });
  });
  const stop = async () => {
    child.kill();
    await exited;
  };
  const lines = createInterface({ input: child.stdout });
  const deadline = setTimeout(() => child.kill(), timeout);
  try {
    const url = await Promise.race([
      new Promise<string>((resolve) => lines.once("line", resolve)),
      exited.then(() => {
        throw new Error("birka serve exited before printing its URL");
      }),
    ]);
    return { url, stop };
  } catch (error) {
    await stop();
    throw error;
  } finally {
    clearTimeout(deadline);
    lines.close();
  }
}

interface Demo {
  url: string;
  dataDir: string;
  /** Runs the CLI against the demo Store and returns its stdout. */
  cli: (...args: string[]) => string;
  stop: () => Promise<void>;
  restart: () => Promise<void>;
}

/** Both Vite and Playwright seed an isolated Store with the released CLI commands. */
export async function withDemo(
  use: (demo: Demo) => Promise<void>,
  actorEnv: Record<string, string> = { BIRKA_ACTOR: "demo" },
) {
  const binary = binaryPath();
  const deadline = Date.now() + 30_000;
  const remaining = () => Math.max(1, deadline - Date.now());
  const cwd = mkdtempSync(join(tmpdir(), "birka-web-"));
  const env = {
    ...actorEnv,
    HOME: cwd,
    TMPDIR: cwd,
    USER: "demo",
    BIRKA_DATA_DIR: join(cwd, "data"),
    BIRKA_CONFIG_DIR: join(cwd, "config"),
  };
  const cli = (...args: string[]) =>
    execFileSync(binary, args, {
      cwd,
      env,
      timeout: remaining(),
      encoding: "utf8",
    });
  try {
    cli("init", "Demo");
    cli("create", "--title", "Review the release notes");
    cli("create", "--title", "Publish the first build");
    cli("close", "1");
    let server = await serve(binary, cwd, env, "0", remaining());
    try {
      await use({
        url: server.url,
        dataDir: env.BIRKA_DATA_DIR,
        cli,
        stop: () => server.stop(),
        restart: async () => {
          server = await serve(
            binary,
            cwd,
            env,
            new URL(server.url).port,
            remaining(),
          );
        },
      });
    } finally {
      await server.stop();
    }
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
}
