// No `@/` imports, and only types from the client:
// `node --test src/lib/alert-destination.test.mjs` loads this file.

import type { Types } from "komodo_client";

type Kind = Types.AlertData["type"];

/** The kinds of alert Komodo still opens, by the name they show. */
const LIVE_KIND_NAMES = {
  ServerDisk: "Disk usage",
  ServerUnreachable: "Server offline",
  JobFailed: "Job failed",
} as const satisfies { [kind in Kind]?: string };

export type LiveKind = keyof typeof LIVE_KIND_NAMES;

export const LIVE_KINDS = Object.keys(LIVE_KIND_NAMES) as LiveKind[];

/** The plain name of a kind Komodo still opens. */
export function liveKindName(kind: string): string | undefined {
  return kind in LIVE_KIND_NAMES
    ? LIVE_KIND_NAMES[kind as LiveKind]
    : undefined;
}

/** The jobs, as the messages about them say it too. */
const JOB_NAMES: { [job in `${Types.JobKind}`]: string } = {
  BackupDatabase: "Database backup",
  RotateServerKeys: "Key rotation",
};

/** The name an alert has for what it is about, if it has one. */
export function alertName(alert: Types.AlertData): string | undefined {
  if (alert.type === "JobFailed") return JOB_NAMES[alert.data.job];
  return "name" in alert.data ? alert.data.name : undefined;
}
