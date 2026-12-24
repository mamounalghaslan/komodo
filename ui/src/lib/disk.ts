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

/**
 * Bytes, short enough for a table cell: "0", "200 MB", "55 GB". Core
 * writes them the same way (`format_bytes` in `bin/core/src/disk/mod.rs`),
 * and the tests of both have the same table.
 */
export function fmtBytes(bytes: number) {
  if (bytes <= 0) return "0";
  // The next unit from where rounding would show 1024 of this one.
  if (bytes >= TB - GB / 2) return `${(bytes / TB).toFixed(1)} TB`;
  if (bytes >= GB - MB / 2) return `${(bytes / GB).toFixed(0)} GB`;
  if (bytes >= MB - KB / 2) return `${(bytes / MB).toFixed(0)} MB`;
  return `${Math.max(1, Math.round(bytes / KB))} KB`;
}

/**
 * The labels of a chart's axis up to `max` bytes: whole numbers of one
 * unit, so [fmtBytes] shows no two of them the same.
 */
export function byteTicks(max: number) {
  // The next unit from 1000 on: a step may be 500.
  const unit = [TB, GB, MB].find((unit) => max >= unit * (1000 / 1024)) ?? KB;
  const steps = [1, 2, 5, 10, 20, 50, 100, 200].map((n) => n * unit);
  const step = steps.find((step) => step >= max / 4) ?? 500 * unit;
  const count = Math.max(1, Math.ceil(max / step));
  return Array.from({ length: count + 1 }, (_, i) => i * step);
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
  /**
   * Unique among the rows of all servers, and new with each scan: what
   * was selected before isn't selected in what a new scan found.
   */
  id: string;
  server_id: string;
  server_name: string;
  scan_id: string;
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
  for (const scan of scans) {
    const { server_id, server_name = "" } = scan;
    const scan_id = scanId(scan);
    for (const item of scan.items ?? []) {
      if (item.deleted_at) continue;
      const { key, name } = groupOf(item);
      const id = JSON.stringify([server_id, scan_id, item.kind, ...key]);
      const group = groups.get(id);
      if (!group) {
        groups.set(id, {
          id,
          server_id,
          server_name,
          scan_id,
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

const scanId = (scan: Types.DiskScan) => scan._id?.$oid ?? "";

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
 * What deleting the items may lose for good, as sentences. If there is
 * any, it has to be confirmed by typing.
 */
export function lostForGood(items: Types.DiskItem[]) {
  const of = (kind: `${Types.DiskItemKind}`) =>
    items.filter((item) => item.kind === kind);
  const warnings: string[] = [];
  if (of("Volume").length) {
    warnings.push("Volumes can't be recovered.");
  }
  if (of("Container").length) {
    warnings.push("Files saved inside a container are lost for good.");
  }
  if (
    of("Image").some(({ origin }) => {
      const from: `${Types.ImageOrigin}` | undefined = origin;
      return from !== "Pulled";
    })
  ) {
    warnings.push("An image here may be the only copy.");
  }
  return warnings;
}

/**
 * The `selected` items of a server and the stopped containers which
 * keep the selected images: Docker deletes an image only after them.
 * `items` are all of the server's last scan, and give the order.
 */
export function withBlockers(
  selected: Types.DiskItem[],
  items: Types.DiskItem[],
): Types.DiskItem[] {
  const ids = new Set(selected.map(itemKey));
  const blockers = new Set(selected.flatMap((item) => item.blocked_by ?? []));
  return items.filter(
    (item) =>
      ids.has(itemKey(item)) || (isContainer(item) && blockers.has(item.id)),
  );
}

/** Only the kind and the id together name an item. */
const itemKey = ({ kind, id }: Types.DiskItem) => `${kind} ${id}`;

const isContainer = (item: Types.DiskItem) =>
  (item.kind as `${Types.DiskItemKind}`) === "Container";

/** What is to be deleted on one server: one `CleanDisk` request. */
export interface ServerCleanup {
  server_id: string;
  server_name: string;
  scan_id: string;
  items: Types.DiskItem[];
  /** Those of the `items` which are only there for a selected image. */
  added: Types.DiskItem[];
}

/** The cleanup of the selected `rows`, of these `scans`. */
export function planCleanup(
  rows: DiskItemGroup[],
  scans: Types.DiskScan[],
): ServerCleanup[] {
  return scans.flatMap((scan) => {
    const selected = rows
      .filter(({ scan_id }) => scan_id === scanId(scan))
      .flatMap(({ items }) => items);
    if (!selected.length) return [];
    const items = withBlockers(selected, scan.items ?? []);
    const chosen = new Set(selected.map(itemKey));
    return {
      server_id: scan.server_id,
      server_name: scan.server_name ?? "",
      scan_id: scanId(scan),
      items,
      added: items.filter((item) => !chosen.has(itemKey(item))),
    };
  });
}

/**
 * Whether the cleanup may free less than its items' sizes: the build
 * cache can still have layers of an image, and a scan doesn't tell which.
 * They go when it is deleted too.
 */
export function mayFreeLess(plan: ServerCleanup[]) {
  return plan.some(({ items }) => {
    const kinds = items.map(({ kind }): `${Types.DiskItemKind}` => kind);
    return kinds.includes("Image") && !kinds.includes("BuildCache");
  });
}

/** Whether a container in this state neither runs nor will by itself. */
export function isStopped(state: `${Types.ContainerStateStatusEnum}`) {
  return ["exited", "dead", "created"].includes(state);
}

/**
 * The cleanup of these containers of any servers. Only what a server's
 * last scan found can be deleted: the others are `missing`.
 */
export function planContainers<
  C extends { server_id: string; id?: string },
>(
  containers: C[],
  scans: Types.DiskScan[],
): { plan: ServerCleanup[]; missing: C[] } {
  const found = new Set<C>();
  const plan = scans.flatMap((scan) => {
    const items = (scan.items ?? []).filter((item) => {
      const container = containers.find(
        ({ server_id, id }) =>
          isContainer(item) && server_id === scan.server_id && id === item.id,
      );
      if (container) found.add(container);
      return !!container;
    });
    if (!items.length) return [];
    return {
      server_id: scan.server_id,
      server_name: scan.server_name ?? "",
      scan_id: scanId(scan),
      items,
      added: [],
    };
  });
  return { plan, missing: containers.filter((c) => !found.has(c)) };
}

/**
 * Whether the `scans` no longer have what the cleanup was made from: a
 * server was scanned again, or an item is gone.
 */
export function isOutdated(plan: ServerCleanup[], scans: Types.DiskScan[]) {
  return plan.some(({ scan_id, items }) => {
    const scan = scans.find((scan) => scanId(scan) === scan_id);
    const there = new Set(scan?.items?.map(itemKey));
    return items.some((item) => !there.has(itemKey(item)));
  });
}

/** Row ids, as the table keeps its selection. */
export type RowSelection = Record<string, true>;

/** The rows which the cleanup deletes completely. */
export function selectedRows(
  rows: DiskItemGroup[],
  plan: ServerCleanup[],
): RowSelection {
  const going = new Set(
    plan.flatMap(({ scan_id, items }) =>
      items.map((item) => `${scan_id} ${itemKey(item)}`),
    ),
  );
  const selected: RowSelection = {};
  for (const { id, scan_id, items } of rows) {
    if (items.every((item) => going.has(`${scan_id} ${itemKey(item)}`))) {
      selected[id] = true;
    }
  }
  return selected;
}

/**
 * The rows `selected` by hand after the table changed what it shows as
 * selected from `shown` to `next`. The difference: `shown` also has the
 * containers which go with an image. Deselecting such a container
 * deselects the image, which can't go without it.
 */
export function changeSelection(
  rows: DiskItemGroup[],
  selected: RowSelection,
  shown: RowSelection,
  next: RowSelection,
): RowSelection {
  const result = { ...selected };
  for (const id of Object.keys(next)) {
    if (next[id] && !shown[id]) result[id] = true;
  }
  const kept = new Set<string>();
  for (const { id, scan_id, items } of rows) {
    if (!shown[id] || next[id]) continue;
    delete result[id];
    for (const item of items) {
      if (isContainer(item)) kept.add(`${scan_id} ${item.id}`);
    }
  }
  for (const { id, scan_id, items } of rows) {
    const needs = items.flatMap((item) => item.blocked_by ?? []);
    if (needs.some((container) => kept.has(`${scan_id} ${container}`))) {
      delete result[id];
    }
  }
  return result;
}

/** What was known after one click on "Scan now". */
export interface ScanRun {
  /** When its first server started, Unix timestamp in milliseconds. */
  started_at: number;
  /**
   * What could be freed on all servers. One it didn't scan counts as
   * its scan before found it: less scanned isn't less to free.
   */
  bytes: number;
  /** How many servers it scanned. */
  servers: number;
}

/**
 * The scans of the past by the click which started them, oldest first.
 * `servers` are the ids of those there are now: a deleted one only
 * counts in the scans it was part of.
 */
export function runs(
  points: Types.DiskScanPoint[],
  servers: string[],
): ScanRun[] {
  const found = new Map<
    string,
    { started_at: number; scanned: Map<string, number> }
  >();
  for (const { run_id, server_id, started_at, bytes } of points) {
    const id = run_id || `${server_id} ${started_at}`;
    const run = found.get(id) ?? { started_at, scanned: new Map() };
    run.started_at = Math.min(run.started_at, started_at);
    run.scanned.set(server_id, bytes);
    found.set(id, run);
  }
  let known = new Map<string, number>();
  return [...found.values()]
    .sort((a, b) => a.started_at - b.started_at)
    .map(({ started_at, scanned }) => {
      const all = [...new Map([...known, ...scanned])];
      known = new Map(all.filter(([id]) => servers.includes(id)));
      return {
        started_at,
        bytes: all.reduce((sum, [, bytes]) => sum + bytes, 0),
        servers: scanned.size,
      };
    });
}

/**
 * The size of a volume and when it was measured, if the last scans did:
 * they only measure those which no container has.
 */
export function measuredVolume(
  scans: Types.DiskScan[],
  server_id: string,
  name: string,
  created: string | undefined,
): { bytes: number; measured_at: number } | undefined {
  const scan = scans.find((scan) => scan.server_id === server_id);
  const item = scan?.items?.find(({ kind, id }) => {
    const itemKind: `${Types.DiskItemKind}` = kind;
    return id === name && (itemKind === "Volume" || itemKind === "CiCache");
  });
  if (!scan || !item || !isSameVolume(item, created)) return undefined;
  return { bytes: item.bytes ?? 0, measured_at: scan.started_at };
}

/** Whether it isn't another one, created again under the same name. */
export function isSameVolume(
  { created_at }: Pick<Types.DiskItem, "created_at">,
  /** As Docker tells it, eg. "2026-12-23T08:00:00Z". */
  created: string | undefined,
) {
  return !!created_at && !!created && Date.parse(created) === created_at;
}

/**
 * How full Docker's disk is, and would be after deleting all that was
 * found, in percent. Undefined when the agent couldn't tell which disk
 * it is. The disk was measured by the scan: what a cleanup deleted
 * since is taken off, which only the `points` (of all scans, as they
 * were measured) still know.
 */
export function diskUse(
  scan: Types.DiskScan,
  points: Types.DiskScanPoint[],
): { now: number; after: number } | undefined {
  if (!scan.disk?.total_bytes) return undefined;
  const { used_bytes, total_bytes } = scan.disk;
  const left = scan.totals?.bytes ?? 0;
  const measured = points.find(
    ({ server_id, started_at }) =>
      server_id === scan.server_id && started_at === scan.started_at,
  );
  const deleted = Math.max(0, (measured?.bytes ?? left) - left);
  const percent = (bytes: number) =>
    (Math.max(0, bytes) / total_bytes) * 100;
  return {
    now: percent(used_bytes - deleted),
    after: percent(used_bytes - deleted - left),
  };
}

/** Why the scan of this finished Update failed, undefined if it didn't. */
export function scanError({
  success,
  logs,
}: Pick<Types.Update, "success" | "logs">): string | undefined {
  if (success) return undefined;
  const errors = logs
    .filter((log) => !log.success)
    .map((log) => errorText(log.stderr));
  return errors.join(". ") || "The scan failed.";
}

/** How a scan of a server ended. */
export interface ScanResult {
  /** Why it failed, or was refused. */
  error?: string;
}

/** What to tell about containers which can't be deleted. */
export interface MissingNote {
  text: string;
  error?: string;
  /** Whether a scan may help. */
  canScan: boolean;
}

/**
 * Why these `containers` of a server aren't in its last scan, the only
 * thing one can delete from. `result` is that of a scan made for them:
 * only a good one tells that they can't be deleted.
 */
export function missingNote(
  server: string,
  containers: string[],
  result: ScanResult | undefined,
): MissingNote {
  const names = containers.join(", ");
  if (!result) {
    return {
      text: `Not in the last scan of ${server}, so they can't be deleted yet: ${names}`,
      canScan: true,
    };
  }
  const { error } = result;
  if (error !== undefined) {
    return {
      text: `${server} couldn't be scanned, so these can't be deleted yet: ${names}`,
      error,
      canScan: true,
    };
  }
  return {
    text: `The scan of ${server} didn't find these, so they can't be deleted: ${names}`,
    canScan: false,
  };
}

/** What a cleanup did, from the log of its Update. */
export interface CleanupResult {
  /** Whether nothing of it is left. */
  success: boolean;
  /** Whether it may have deleted more than it tells: the agent's answer got lost. */
  unknown: boolean;
  /** How many items it is known to have deleted. */
  deleted: number;
  /** What happened to each of the others, a sentence each. */
  others: string[];
  /** The free space before and after, if the agent could tell. */
  free?: string;
  /** What went wrong with the cleanup as a whole. */
  errors: string[];
}

/**
 * Core (`cleanup_log` in `bin/core/src/disk/mod.rs`) writes one line
 * per item, `Volume data (12 GB): deleted`, and the free space last.
 * Any line which isn't known is kept as it is: nothing may look
 * deleted which isn't.
 */
export function cleanupResult({
  success,
  logs,
}: Pick<Types.Update, "success" | "logs">): CleanupResult {
  const result: CleanupResult = {
    success,
    unknown: false,
    deleted: 0,
    others: [],
    errors: [],
  };
  for (const { stdout, stderr } of logs) {
    // Also the only sign of it when Core restarted meanwhile: that
    // Update has no lines of items.
    if (stderr.includes("may have been deleted")) result.unknown = true;
    if (!stdout) {
      if (stderr) result.errors.push(errorText(stderr));
      continue;
    }
    for (const line of stdout.split("\n")) {
      // The first brackets are the size: no name of an item has any.
      if (/^[^(]*\((0|[\d.]+ [KMGT]B)\): deleted$/.test(line)) {
        result.deleted += 1;
      } else if (line.startsWith("Free space before: ")) {
        if (!line.includes("unknown")) result.free = line;
      } else if (line.trim()) {
        if (/^[^(]*\((0|[\d.]+ [KMGT]B)\): unknown, /.test(line)) {
          result.unknown = true;
        }
        result.others.push(line.replace(/ \((0|[\d.]+ [KMGT]B)\): /, ": "));
      }
    }
  }
  return result;
}

/** What became of a server's cleanup. */
export interface CleanupOutcome {
  update_id?: string;
  /** Undefined when it was refused, or can't be followed. */
  result?: CleanupResult;
  /** Why there is no result. */
  error?: string;
  /** Without a result: whether it may have run, or still runs. */
  unknown?: boolean;
}

/** Whether it isn't known what a cleanup deleted. */
export function isUnknown({ result, unknown }: CleanupOutcome) {
  return !!(result?.unknown || unknown);
}

/**
 * Whether Core refused a request, so that nothing ran. Without an answer,
 * or with one of a proxy which got none, Core may have started it.
 */
export function isRefusal(error: unknown) {
  const status = (error as { status?: number } | undefined)?.status ?? 0;
  return status >= 400 && ![502, 503, 504].includes(status);
}

/** How the cleanup of all its servers went, for a title: the worst of it. */
export function cleanupTitle(outcomes: CleanupOutcome[]) {
  if (outcomes.some(isUnknown)) return "Result unknown";
  if (outcomes.every(({ result }) => result?.success)) return "Cleanup done";
  return outcomes.some(({ result }) => result?.success || result?.deleted)
    ? "Cleanup partly done"
    : "Cleanup failed";
}

/** An error in a log of Core as one line, without its markup. */
export function errorText(log: string) {
  const [error, ...trace] = log
    .replace(/<\/?span[^>]*>/g, "")
    .replace(/^ERROR: /, "")
    .split(/\n+(?:TRACE:$|\t\d+: )/m)
    .map((text) => text.trim())
    // A technical note that the error is from the agent.
    .filter((text) => text && !text.startsWith("Decoded error message over"));
  return [error, ...trace].join(": ");
}

/**
 * A random UUID for the servers scanned together. The browser's own
 * `crypto.randomUUID` is missing on a page loaded over plain http.
 */
export function newRunId() {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = [...bytes].map((byte) => byte.toString(16).padStart(2, "0"));
  return hex.join("").replace(/^(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-");
}
