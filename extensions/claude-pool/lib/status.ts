import fs from "node:fs";
import path from "node:path";

export const MOUNT = "proxy";

export interface Mount {
  upstream: string;
  entry: string;
}

export interface Console {
  port: number;
  pagePort: number | null;
  entry: string;
}

export function mountOf(dir: string): Mount {
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, "extension.json"), "utf8")) as { mounts?: { name?: string; upstream?: string; entry?: string }[] };
  const mount = (manifest.mounts ?? []).find((m) => m.name === MOUNT);
  return { upstream: mount?.upstream ?? "", entry: mount?.entry || "/" };
}

// A paired host's relay serves the page on a port other than its recorded one,
// where the recorded mount port means nothing.
export function consoleOf(dir: string, id: string, entry: string): Console | null {
  let ports: Record<string, { port?: number }>;
  try {
    ports = JSON.parse(fs.readFileSync(path.join(path.dirname(path.dirname(dir)), "extensions-data", "mounts.json"), "utf8"));
  } catch {
    return null;
  }
  const port = ports[`${id}/${MOUNT}`]?.port;
  if (!port) return null;
  return { port, pagePort: ports[id]?.port ?? null, entry };
}
