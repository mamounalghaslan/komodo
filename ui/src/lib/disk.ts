// What a disk scan found, as the pages show it.
//
// No `@/` imports: `node --test src/lib/disk.test.mjs` loads this file
// directly.

import type { Types } from "komodo_client";

const KB = 1024;
const MB = KB * 1024;
const GB = MB * 1024;
const TB = GB * 1024;
const DAY = 86_400_000;

/** Bytes, short enough for a table cell: "0", "200 MB", "55 GB". */
export function fmtBytes(bytes: number) {
  if (bytes <= 0) return "0";
  // The next unit from where rounding would show 1024 of this one.
  if (bytes >= TB - GB / 2) return `${(bytes / TB).toFixed(1)} TB`;
  if (bytes >= GB - MB / 2) return `${(bytes / GB).toFixed(0)} GB`;
  if (bytes >= MB - KB / 2) return `${(bytes / MB).toFixed(0)} MB`;
  return `${Math.max(1, Math.round(bytes / KB))} KB`;
}

/** How long ago a Unix timestamp (ms) was. Docker doesn't know every one. */
export function fmtDaysAgo(ms: number | undefined, now = Date.now()) {
  if (ms === undefined) return "Unknown";
  const days = Math.floor((now - ms) / DAY);
  if (days < 1) return "Today";
  if (days === 1) return "Yesterday";
  if (days < 60) return `${days} days ago`;
  return `${Math.round(days / 30.4)} months ago`;
}

/** One row of the cleanup page: an item, or several which belong together. */
export interface DiskItemGroup {
  /** Unique among the rows of all servers. */
  id: string;
  server_id: string;
  server_name: string;
  kind: Types.DiskItemKind;
  name: string;
  project?: string;
  /** How many Docker objects it stands for. */
  count: number;
  bytes: number;
  /** The latest use, when Docker knows one. */
  last_used_at?: number;
  items: Types.DiskItem[];
}

/**
 * The rows of the scans: the stopped containers of a compose project
 * are one per server, and so are the CI cache volumes. Items a cleanup
 * deleted are left out.
 */
export function groupItems(scans: Types.DiskScan[]): DiskItemGroup[] {
  const groups = new Map<string, DiskItemGroup>();
  for (const { server_id, server_name = "", items = [] } of scans) {
    for (const item of items) {
      if (item.deleted_at) continue;
      const { key, name } = groupOf(item);
      const id = JSON.stringify([server_id, item.kind, ...key]);
      const group = groups.get(id);
      if (!group) {
        groups.set(id, {
          id,
          server_id,
          server_name,
          kind: item.kind,
          name,
          project: item.project || undefined,
          count: item.count ?? 1,
          bytes: item.bytes ?? 0,
          last_used_at: item.last_used_at || undefined,
          items: [item],
        });
        continue;
      }
      group.items.push(item);
      group.count += item.count ?? 1;
      group.bytes += item.bytes ?? 0;
      if ((item.last_used_at ?? 0) > (group.last_used_at ?? 0)) {
        group.last_used_at = item.last_used_at;
      }
    }
  }
  return [...groups.values()];
}

/** What an item shares with those of its row, and the row's name. */
function groupOf(item: Types.DiskItem): { key: string[]; name: string } {
  const kind: `${Types.DiskItemKind}` = item.kind;
  switch (kind) {
    case "Container":
      return item.project
        ? { key: [item.project], name: item.project }
        : { key: [], name: "No project" };
    case "CiCache":
      return { key: [], name: "GitLab CI cache volumes" };
    default:
      return { key: [item.id], name: item.name || item.id };
  }
}

/** Whether an image can be had again, as far as Docker tells. */
export function imageText(item: Types.DiskItem) {
  const origin: `${Types.ImageOrigin}` | undefined = item.origin;
  switch (origin) {
    case "Pulled":
      return `Was pulled from ${item.registry || "a registry"}`;
    case "Built":
      return "Built here, may be the only copy";
    default:
      return "Origin unknown, may be the only copy";
  }
}

/**
 * Whether deleting the items could lose something for good, which has
 * to be confirmed by typing.
 */
export function needsTyping(items: Types.DiskItem[]) {
  return items.some((item) => {
    const kind: `${Types.DiskItemKind}` = item.kind;
    const origin: `${Types.ImageOrigin}` | undefined = item.origin;
    return kind === "Volume" || (kind === "Image" && origin !== "Pulled");
  });
}
