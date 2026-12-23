import { fmtBytes, runs } from "@/lib/disk";
import { useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { CHART_TOOLTIP, SERIES_COLORS } from "@/resources/server/stats/charts";
import { Text } from "@mantine/core";
import { fmtDateWithMinutes, Section } from "mogh_ui";
import { useMemo } from "react";
import {
  Bar,
  BarChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

/** What each scan of the past found, a cleanup after it not counted. */
export default function ScanHistory() {
  const points = useRead("ListDiskScanHistory", {}).data;
  const data = useMemo(() => runs(points ?? []), [points]);
  const servers = (startedAt: number) =>
    data.find(({ started_at }) => started_at === startedAt)?.servers ?? 0;
  return (
    <Section
      withBorder
      title="Previous scans"
      titleFz="h3"
      icon={<ICONS.History size="1.2rem" />}
      description="What could be freed at each scan, all scanned servers together."
    >
      {points && !data.length && <Text c="dimmed">Not scanned</Text>}
      {data.length > 0 && (
        <ResponsiveContainer width="100%" height={200}>
          <BarChart
            data={data}
            margin={{ top: 5, right: 5, bottom: 0, left: 0 }}
          >
            <CartesianGrid
              strokeDasharray="3 3"
              stroke="rgba(128,128,128,0.15)"
              vertical={false}
            />
            <XAxis
              dataKey="started_at"
              tickFormatter={(ts: number) =>
                new Date(ts).toLocaleDateString(undefined, {
                  month: "short",
                  day: "numeric",
                })
              }
              tick={{ fontSize: 11, fill: "var(--mantine-color-dimmed)" }}
              axisLine={false}
              tickLine={false}
            />
            <YAxis
              tickFormatter={fmtBytes}
              tick={{ fontSize: 11, fill: "var(--mantine-color-dimmed)" }}
              axisLine={false}
              tickLine={false}
              width={60}
            />
            <Tooltip
              {...CHART_TOOLTIP}
              labelFormatter={(ts) =>
                `${fmtDateWithMinutes(new Date(Number(ts)))}, ${servers(Number(ts))} server${servers(Number(ts)) === 1 ? "" : "s"}`
              }
              cursor={{ fill: "rgba(128,128,128,0.1)" }}
              formatter={(value) => [fmtBytes(Number(value)), "Can be freed"]}
            />
            <Bar
              dataKey="bytes"
              fill={SERIES_COLORS[0]}
              radius={[4, 4, 0, 0]}
              maxBarSize={28}
              isAnimationActive={false}
            />
          </BarChart>
        </ResponsiveContainer>
      )}
    </Section>
  );
}
