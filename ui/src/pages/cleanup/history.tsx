import { byteTicks, fmtBytes, runs } from "@/lib/disk";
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
  const allServers = useRead(
    "ListServers",
    { limit: 0 },
    { refetchInterval: 15_000 },
  ).data;
  const data = useMemo(
    () => runs(points ?? [], (allServers ?? []).map(({ id }) => id)),
    [points, allServers],
  );
  const ticks = byteTicks(Math.max(0, ...data.map(({ bytes }) => bytes)));
  /** The day, and the time if there are more bars of that day. */
  const label = (ts: number) => {
    const day = new Date(ts).toDateString();
    const several =
      data.filter((run) => new Date(run.started_at).toDateString() === day)
        .length > 1;
    return new Date(ts).toLocaleString(undefined, {
      month: "short",
      day: "numeric",
      ...(several ? { hour: "numeric", minute: "2-digit" } : {}),
    });
  };
  const servers = (startedAt: number) =>
    data.find(({ started_at }) => started_at === startedAt)?.servers ?? 0;
  return (
    <Section
      withBorder
      title="Previous scans"
      titleFz="h3"
      icon={<ICONS.History size="1.2rem" />}
      description="What could be freed at each scan, on all servers together. A server that wasn't scanned counts as its last scan found it: cleanups since then aren't taken off."
    >
      {points && !points.length && <Text c="dimmed">Not scanned</Text>}
      {allServers && data.length > 0 && (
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
              tickFormatter={label}
              tick={{ fontSize: 11, fill: "var(--mantine-color-dimmed)" }}
              axisLine={false}
              tickLine={false}
            />
            <YAxis
              tickFormatter={fmtBytes}
              ticks={ticks}
              domain={[0, ticks[ticks.length - 1]]}
              tick={{ fontSize: 11, fill: "var(--mantine-color-dimmed)" }}
              axisLine={false}
              tickLine={false}
              width={70}
            />
            <Tooltip
              {...CHART_TOOLTIP}
              labelFormatter={(ts) =>
                `${fmtDateWithMinutes(new Date(Number(ts)))}, ${servers(Number(ts))} server${servers(Number(ts)) === 1 ? "" : "s"} scanned`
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
