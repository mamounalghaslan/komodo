// What the historical stats charts of a Server page and of the Stats
// page share: the chart list with icons, the granularity picker, the
// value formats and the tooltip style. The data side is in
// lib/stat-charts.ts.

import { ICONS } from "@/lib/icons";
import {
  isGpuStat,
  isLonePoint,
  StatType,
  statTypeOrder,
} from "@/lib/stat-charts";
import { useStatsGranularity } from "@/resources/server/hooks";
import { Select } from "@mantine/core";
import { Types } from "tegu_client";
import { Download, Upload } from "lucide-react";
import { fmtSizeBytes } from "mogh_ui";
import { ReactNode } from "react";
import type { DotItemDotProps } from "recharts";

const STAT_ICONS: Record<StatType, ReactNode> = {
  "Load Average": <ICONS.LoadAvg size="1.1rem" />,
  Cpu: <ICONS.Cpu size="1.1rem" />,
  Memory: <ICONS.Memory size="1.1rem" />,
  Disk: <ICONS.Disk size="1.1rem" />,
  Gpu: <ICONS.Gpu size="1.1rem" />,
  "Gpu Memory": <ICONS.Gpu size="1.1rem" />,
  "Network Ingress": <Download size="1.1rem" />,
  "Network Egress": <Upload size="1.1rem" />,
};

/**
 * The charts, in the order shown, with their icons. The GPU ones only
 * `withGpu`: when some of the charted records have GPU stats.
 */
export function statTypes(withGpu: boolean): [StatType, ReactNode][] {
  return statTypeOrder(withGpu).map((type) => [type, STAT_ICONS[type]]);
}

/**
 * Fixed categorical palette for chart series: the Servers of the Stats
 * page, the GPU charts of a Server (Mantine hues, CVD-separation and
 * contrast validated on light and dark surfaces).
 */
export const SERIES_COLORS = [
  "#1c7ed6", // blue.7
  "#e8590c", // orange.8
  "#0ca678", // teal.7
  "#be4bdb", // grape.6
  "#f03e3e", // red.7
  "#1098ad", // cyan.7
  "#7950f2", // violet.6
  "#d6336c", // pink.7
];

/** The `dot` of a line: only for a record between two outages. */
export function loneDot({ cx, cy, index, points, stroke }: DotItemDotProps) {
  if (!isLonePoint(points, index)) return null;
  return <circle cx={cx} cy={cy} r={2.5} fill={stroke} />;
}

const GRANULARITIES = [
  Types.Timelength.FiveSeconds,
  Types.Timelength.FifteenSeconds,
  Types.Timelength.ThirtySeconds,
  Types.Timelength.OneMinute,
  Types.Timelength.FiveMinutes,
  Types.Timelength.FifteenMinutes,
  Types.Timelength.ThirtyMinutes,
  Types.Timelength.OneHour,
  Types.Timelength.SixHours,
  Types.Timelength.OneDay,
];

/** The granularity of the historical charts, shared by both pages. */
export function GranularitySelect() {
  const [granularity, setGranularity] = useStatsGranularity();
  return (
    <Select
      value={granularity}
      onChange={(granularity) =>
        granularity && setGranularity(granularity as Types.Timelength)
      }
      data={GRANULARITIES}
      w={120}
      aria-label="Granularity"
    />
  );
}

export { isGpuStat };

export function isNetworkStat(type: StatType) {
  return type === "Network Ingress" || type === "Network Egress";
}

/** A value on a chart's Y axis. */
export function fmtStatTick(type: StatType, value: number) {
  if (isNetworkStat(type)) return fmtSizeBytes(value);
  if (type === "Load Average") return value.toFixed(1);
  return `${value.toFixed(0)}%`;
}

/** A value in a chart's tooltip. */
export function fmtStatValue(type: StatType, value: number) {
  if (isNetworkStat(type)) return fmtSizeBytes(value);
  if (type === "Load Average") return value.toFixed(2);
  return `${value.toFixed(1)}%`;
}

/**
 * The text of an axis (recharts `tick`). The size is in `style` too,
 * with its unit: recharts measures with that alone, and otherwise breaks
 * a label that fits.
 */
export const chartTick = (fontSize: number) => ({
  fontSize,
  style: { fontSize: `${fontSize}px` },
  fill: "var(--mantine-color-dimmed)",
});

/** The tooltip look of the charts (recharts `Tooltip` props). */
export const CHART_TOOLTIP = {
  contentStyle: {
    backgroundColor: "var(--mantine-color-dark-7)",
    border: "1px solid var(--mantine-color-dark-4)",
    borderRadius: "var(--mantine-radius-sm)",
    fontSize: 12,
  },
  labelStyle: { color: "var(--mantine-color-dimmed)" },
  labelFormatter: (label: unknown) => new Date(Number(label)).toLocaleString(),
};
