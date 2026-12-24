// What an alert tells, as names and values to read.
//
// No `@/` imports, and only types from the client:
// `node --test src/lib/alert-facts.test.mjs` loads this file.

import type { Types } from "komodo_client";
import { fieldName } from "./config-text.ts";
import { usagePercent } from "./stats.ts";

type DiskAlert = Extract<Types.AlertData, { type: "ServerDisk" }>["data"];

/** "96%" */
export function diskPercent(disk: Pick<DiskAlert, "used_gb" | "total_gb">) {
  return `${(usagePercent(disk.used_gb, disk.total_gb) ?? 0).toFixed(0)}%`;
}

/** Which disk an alert is about, and how full it is: "/data at 96%". */
export function alertDisk(alert: Types.AlertData): string | undefined {
  if (alert.type !== "ServerDisk") return undefined;
  return `${alert.data.path} at ${diskPercent(alert.data)}`;
}

/** What comes after an alert is closed by hand. */
export function closeNote(type: Types.AlertData["type"]) {
  switch (type) {
    case "JobFailed":
      return "A new one opens when the job fails again.";
    case "ServerUnreachable":
      return "No other one opens for this outage, only after the server has answered and goes offline again.";
    default:
      return "A new one opens if its cause is still there.";
  }
}

export type AlertFact = { label: string; value: string };

/** Shown elsewhere (the name, by the target), or of no use to read. */
const LEFT_OUT = ["id", "name", "update_id", "unwatched", "job"];

/**
 * The data of an alert. The kinds of older versions are in the history
 * too: what isn't known here is shown under the name of its field.
 */
export function alertFacts(alert: Types.AlertData): AlertFact[] {
  if (alert.type === "ServerDisk") {
    const { region, path, used_gb, total_gb } = alert.data;
    return [
      ...(region ? [{ label: "Region", value: region }] : []),
      { label: "Disk", value: path },
      {
        label: "Usage",
        value: `${diskPercent(alert.data)}, ${used_gb.toFixed(0)} of ${total_gb.toFixed(0)} GB`,
      },
    ];
  }
  return Object.entries(alert.data as Record<string, unknown>).flatMap(
    ([field, value]) => {
      if (LEFT_OUT.includes(field)) return [];
      if (field === "err") return errorFacts(value);
      const text = factText(field, value);
      return text ? [{ label: fieldName(field), value: text }] : [];
    },
  );
}

/** An error, and what caused it, as Core has it (`_Serror`). */
function errorFacts(err: unknown): AlertFact[] {
  const { error, trace } = (err ?? {}) as Partial<Types._Serror>;
  return [
    ...(error ? [{ label: "Error", value: error }] : []),
    ...(trace?.length ? [{ label: "Caused by", value: trace.join("\n") }] : []),
  ];
}

function factText(field: string, value: unknown): string {
  if (value === null || value === undefined) return "";
  if (typeof value === "number") {
    if (field === "percentage") return `${value.toFixed(1)}%`;
    if (field.endsWith("_gb")) return `${value.toFixed(1)} GB`;
  }
  if (typeof value === "boolean") return value ? "Yes" : "No";
  if (Array.isArray(value) && value.every((v) => typeof v !== "object")) {
    return value.join(", ");
  }
  return typeof value === "object"
    ? JSON.stringify(value, null, 2)
    : String(value);
}
