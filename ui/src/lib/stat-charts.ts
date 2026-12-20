// The historical stats charts of a Server page and of the Stats page:
// what each chart plots, and how often its data is fetched.
//
// No `@/` imports: `node --test src/lib/stat-charts.test.mjs` loads
// this file directly.

import type { Types } from "komodo_client";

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

/**
 * The GPUs (by index, ascending) of the records, each a series on the
 * Server page's GPU charts when there are several.
 */
export function gpuIndexes(stats: Types.SystemStatsRecord[]) {
  const indexes = new Set<number>();
  for (const stat of stats) {
    for (const gpu of stat.gpus ?? []) indexes.add(gpu.index);
  }
  return [...indexes].sort((a, b) => a - b);
}

/**
 * A single GPU's value on a GPU chart (a percentage), `null` when
 * the record doesn't have the GPU: a gap in its line, not an idle 0 %.
 */
export function gpuValue(
  stat: Types.SystemStatsRecord,
  index: number,
  type: "Gpu" | "Gpu Memory",
) {
  const gpu = stat.gpus?.find((gpu) => gpu.index === index);
  if (!gpu) return null;
  if (type === "Gpu") return gpu.usage_perc || 0;
  return gpu.mem_total_gb > 0 ? (100 * gpu.mem_used_gb) / gpu.mem_total_gb : 0;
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
