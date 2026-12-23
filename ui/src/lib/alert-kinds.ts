import { Types } from "komodo_client";

/** The one kind of alert Komodo still opens. */
export const DISK_ALERT = "ServerDisk" satisfies Types.AlertData["type"];

/** The name an alert has for what it is about, if it has one. */
export function alertName(alert: Types.AlertData): string | undefined {
  return "name" in alert.data ? alert.data.name : undefined;
}
