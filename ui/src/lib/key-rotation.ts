// When the servers' keys were rotated: only the Updates tell.
//
// No `@/` imports: `node --test src/lib/key-rotation.test.mjs` loads
// this file directly.

import type { Types } from "komodo_client";

/** The log of a rotation, of one server or of all of them. */
const STAGE = "Rotate Server Keys";

/**
 * The ids of the servers whose key an Update rotated. The daily job
 * skips some (offline, switched off, an old agent) and still succeeds,
 * so what counts is the line its log has for each one it did.
 */
export function rotatedServers(
  update: Pick<Types.Update, "operation" | "target" | "logs">,
  servers: { id: string; name: string }[],
): string[] {
  const operation: `${Types.Operation}` = update.operation;
  const log = update.logs
    .filter((log) => log.stage === STAGE && log.success)
    .map((log) => log.stdout)
    .join("\n");
  if (operation === "RotateAllServerKeys") {
    const names = new Set(
      [...log.matchAll(/^Rotated keys for (.+?) ✅$/gm)].map(([, name]) =>
        // Without the markup of the log.
        name.replaceAll(/<[^>]*>/g, ""),
      ),
    );
    return servers.filter(({ name }) => names.has(name)).map(({ id }) => id);
  }
  if (
    operation === "UpdateServerKey" &&
    log.includes("switched to a new key pair")
  ) {
    return servers
      .filter(({ id }) => id === update.target.id)
      .map(({ id }) => id);
  }
  return [];
}
