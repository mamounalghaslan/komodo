// The historical stats charts of a Server page and of the Stats page:
// what each chart plots, and how often its data is fetched.
//
// No `@/` imports: `node --test src/lib/stat-charts.test.mjs` loads
// this file directly.

import type { Types } from "komodo_client";
import { usagePercent } from "./stats.ts";
import { timelengthMs } from "./timelength.ts";

export type StatType =
  | "Cpu"
  | "Memory"
  | "Disk"
  | "Gpu"
  | "Gpu Memory"
  | "Load Average"
  | "Network Ingress"
  | "Network Egress";

/** The charts, in the order shown. */
export const STAT_TYPE_ORDER: StatType[] = [
  "Load Average",
  "Cpu",
  "Memory",
  "Disk",
  "Gpu",
  "Gpu Memory",
  "Network Ingress",
  "Network Egress",
];

/** A chart's title: the types are also the values Core sorts by. */
export function statTypeName(type: StatType) {
  return type.replace("Cpu", "CPU").replace("Gpu", "GPU");
}

export function isGpuStat(type: StatType) {
  return type === "Gpu" || type === "Gpu Memory";
}

/**
 * The charts to show, in order: the GPU ones only `withGpu`, ie when
 * some of the charted records have GPU stats. Most Servers have no
 * GPU, and theirs would be two empty charts.
 */
export function statTypeOrder(withGpu: boolean) {
  return withGpu
    ? STAT_TYPE_ORDER
    : STAT_TYPE_ORDER.filter((type) => !isGpuStat(type));
}

/**
 * Whether a record has GPU stats: not one of a Server without a
 * (supported) GPU, nor from before its Periphery reported them.
 */
export function hasGpuStats(stat: Types.SystemStatsRecord) {
  return (stat.gpus?.length ?? 0) > 0;
}

/** The stats combined over several devices, which can also be shown for each. */
export type DeviceStatType = "Disk" | "Gpu" | "Gpu Memory";

export function isDeviceStat(type: StatType): type is DeviceStatType {
  return type === "Disk" || isGpuStat(type);
}

/** What the current stats, a table row's stats and a record have in common. */
export type DeviceStats = {
  disks?: Types.SingleDiskUsage[];
  gpus?: Types.SingleGpuUsage[];
};

/** A disk or GPU, with its usage. */
export type StatDevice = {
  /** Unique on its Server, and the same in every record. */
  key: string;
  /** The mount point of a disk, "GPU 0". */
  label: string;
  /** The name of a GPU. */
  name?: string;
  /** `undefined` when it isn't known (a total of 0). */
  percent: number | undefined;
  /** Of the disk, or the GPU's memory. */
  usedGb: number;
  totalGb: number;
};

/**
 * Each device of a stat: the disks by mount point, the GPUs by index.
 * GPUs keep their own index when another one is missing.
 */
export function statDevices(
  stats: DeviceStats | undefined,
  type: DeviceStatType,
): StatDevice[] {
  if (type === "Disk") {
    return [...(stats?.disks ?? [])]
      .sort((a, b) => a.mount.localeCompare(b.mount))
      .map((disk) => ({
        key: disk.mount,
        label: disk.mount,
        percent: usagePercent(disk.used_gb, disk.total_gb),
        usedGb: disk.used_gb,
        totalGb: disk.total_gb,
      }));
  }
  return [...(stats?.gpus ?? [])]
    .sort((a, b) => a.index - b.index)
    .map((gpu) => ({
      key: String(gpu.index),
      label: `GPU ${gpu.index}`,
      name: gpu.name,
      percent:
        type === "Gpu"
          ? gpu.usage_perc
          : usagePercent(gpu.mem_used_gb, gpu.mem_total_gb),
      usedGb: gpu.mem_used_gb,
      totalGb: gpu.mem_total_gb,
    }));
}

/** A device's line on its own chart. */
export type DeviceSeries = {
  key: string;
  label: string;
  name?: string;
  /** `null`: a gap, the record doesn't have the device. Not an idle 0 %. */
  data: { date: number; value: number | null }[];
};

/**
 * Each device found in any of the records (one may have been added,
 * lost or unmounted meanwhile), with its value in every record.
 */
export function deviceSeries(
  records: Types.SystemStatsRecord[],
  type: DeviceStatType,
): DeviceSeries[] {
  const found = new Map<string, StatDevice>();
  const values = records.map((record) => {
    const devices = statDevices(record, type);
    for (const device of devices) found.set(device.key, device);
    return {
      date: record.ts,
      percent: new Map(devices.map(({ key, percent }) => [key, percent ?? 0])),
    };
  });
  return [...found.values()]
    .sort((a, b) =>
      a.label.localeCompare(b.label, undefined, { numeric: true }),
    )
    .map(({ key, label, name }) => ({
      key,
      label,
      name,
      data: values.map(({ date, percent }) => ({
        date,
        value: percent.get(key) ?? null,
      })),
    }));
}

/**
 * A record's value on a chart: a percentage (CPU, memory, disk, GPU),
 * bytes (network) or the 1 minute load. 0 when the record has none (a
 * total of 0 made the Server page's disk chart plot NaN). The GPU
 * values are over all the GPUs: the average usage, and the memory used
 * of their combined total.
 */
export function statValue(stat: Types.SystemStatsRecord, type: StatType) {
  switch (type) {
    case "Cpu":
      return stat.cpu_perc || 0;
    case "Memory":
      return stat.mem_total_gb > 0
        ? (100 * stat.mem_used_gb) / stat.mem_total_gb
        : 0;
    case "Disk":
      return stat.disk_total_gb > 0
        ? (100 * stat.disk_used_gb) / stat.disk_total_gb
        : 0;
    case "Gpu":
      return stat.gpu_perc || 0;
    case "Gpu Memory": {
      const total = stat.gpu_mem_total_gb ?? 0;
      return total > 0 ? (100 * (stat.gpu_mem_used_gb ?? 0)) / total : 0;
    }
    case "Network Ingress":
      return stat.network_ingress_bytes || 0;
    case "Network Egress":
      return stat.network_egress_bytes || 0;
    case "Load Average":
      return stat.load_average?.one ?? 0;
  }
}

/**
 * The time between two records of a chart (`dates`: oldest first): the
 * granularity, or how far apart they really are when the Server is
 * polled less often than that. Two records alone don't tell: there may
 * be an outage between them.
 */
function recordStep(dates: number[], granularity: string) {
  const step = timelengthMs(granularity) ?? 0;
  if (dates.length < 3) return step;
  const spacing = dates
    .slice(1)
    .map((date, i) => date - dates[i])
    .sort((a, b) => a - b);
  return Math.max(step, spacing[Math.floor((spacing.length - 1) / 2)]);
}

/**
 * Whether a point of a line has no neighbour to draw it to (a record
 * between two outages): without a dot it would not be seen.
 */
export function isLonePoint(
  points: readonly { y?: number | null }[],
  index: number,
) {
  const drawn = (i: number) => typeof points[i]?.y === "number";
  return drawn(index) && !drawn(index - 1) && !drawn(index + 1);
}

/** One or two missed polls are no outage: the line goes on. */
const GAP_STEPS = 2.5;

/**
 * The stretches (first and last timestamp) in which a Server has
 * records. Core returns nothing for the time it was unreachable: a
 * line drawn from one stretch to the next would hide the outage.
 */
export function dataRuns(
  dates: number[],
  granularity: string,
): [number, number][] {
  const gap = GAP_STEPS * recordStep(dates, granularity);
  const runs: [number, number][] = [];
  for (const date of dates) {
    const run = runs[runs.length - 1];
    if (run && date - run[1] <= gap) run[1] = date;
    else runs.push([date, date]);
  }
  return runs;
}

/**
 * The rows of a chart (oldest first) with one without values after each
 * stretch of data: it breaks the line there. When the records stop
 * before `now` (when they were last fetched), the chart still goes up
 * to it.
 */
export function withGaps<Row extends { date: number }>(
  rows: Row[],
  granularity: string,
  now: number,
): (Row | { date: number })[] {
  if (rows.length === 0) return rows;
  const dates = rows.map(({ date }) => date);
  const step = recordStep(dates, granularity);
  const ends = new Set(dataRuns(dates, granularity).map(([, end]) => end));
  const last = dates[dates.length - 1];
  const filled = rows.flatMap((row) =>
    ends.has(row.date) && row.date !== last
      ? [row, { date: row.date + step }]
      : [row],
  );
  if (now - last > GAP_STEPS * step) {
    filled.push({ date: last + step }, { date: now });
  }
  return filled;
}

/**
 * A colour (its index) for each charted Server. It goes by the Server's
 * place among all of them by id, ie by age: sorting, searching or
 * filtering repaints none, nor does a new Server. With more Servers
 * than colours, one whose colour is taken gets the next free one.
 */
export function serverColorIndexes(
  allIds: string[],
  chartedIds: string[],
  colors: number,
): Map<string, number> {
  const order = [...allIds].sort();
  const taken = new Set<number>();
  const indexes = new Map<string, number>();
  for (const id of [...chartedIds].sort()) {
    let index = Math.max(order.indexOf(id), 0) % colors;
    while (taken.size < colors && taken.has(index)) {
      index = (index + 1) % colors;
    }
    taken.add(index);
    indexes.set(id, index);
  }
  return indexes;
}

/** How often the records of a granularity (`Timelength`) are refetched. */
export function historicalRefetchMs(granularity: string) {
  if (granularity === "5-sec") return 5_000;
  if (granularity === "15-sec") return 10_000;
  return 15_000;
}

/** How a chart's time axis labels a timestamp: time of day when the chart spans under 2 hours. */
export function fmtChartTime(ts: number, spanMs: number) {
  const date = new Date(ts);
  if (spanMs < 2 * 60 * 60 * 1000) {
    return date.toLocaleTimeString([], {
      hour: "2-digit",
      minute: "2-digit",
    });
  }
  return date.toLocaleString([], {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}
