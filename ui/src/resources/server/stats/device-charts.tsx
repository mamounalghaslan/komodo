import {
  deviceSeries,
  DeviceSeries,
  DeviceStatType,
  fmtChartTime,
  withGaps,
} from "@/lib/stat-charts";
import { useStatsGranularity } from "@/resources/server/hooks";
import { Group, Stack, Text } from "@mantine/core";
import { Types } from "komodo_client";
import { useMemo } from "react";
import {
  CartesianGrid,
  Line,
  LineChart,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import {
  CHART_TOOLTIP,
  fmtStatTick,
  fmtStatValue,
  GranularitySelect,
  loneDot,
} from "./charts";
import { DeviceGroups, ExpandDevices } from "./devices";

/** The records of a Server, oldest first. */
export type DeviceChartGroup = {
  id: string;
  /** Shown above its charts, when there are several Servers. */
  name?: string;
  color: string;
  records: Types.SystemStatsRecord[];
};

/**
 * The button on a combined history chart which opens a chart for each
 * disk / GPU. Nothing when the chart isn't combined over several.
 */
export function ExpandDeviceCharts({
  type,
  groups,
  now,
}: {
  type: DeviceStatType;
  groups: DeviceChartGroup[];
  /** When the records were last fetched. */
  now: number;
}) {
  const series = useMemo(
    () =>
      groups.map(({ id, name, color, records }) => ({
        id,
        name,
        color,
        devices: deviceSeries(records, type),
      })),
    [groups, type],
  );
  if (series.reduce((acc, { devices }) => acc + devices.length, 0) < 2) {
    return null;
  }
  return (
    <ExpandDevices type={type}>
      <Stack>
        <Group justify="flex-end">
          <GranularitySelect />
        </Group>
        <DeviceGroups
          groups={series.map(({ id, name, color, devices }) => ({
            id,
            name,
            items: devices.map((device) => (
              <DeviceChart
                key={device.key}
                type={type}
                device={device}
                color={color}
                now={now}
              />
            )),
          }))}
        />
      </Stack>
    </ExpandDevices>
  );
}

function DeviceChart({
  type,
  device: { label, name, data: records },
  color,
  now,
}: {
  type: DeviceStatType;
  device: DeviceSeries;
  color: string;
  now: number;
}) {
  const [granularity] = useStatsGranularity();
  const data = useMemo(
    () => withGaps(records, granularity, now),
    [records, granularity, now],
  );
  const timeDiff = (data[data.length - 1]?.date ?? 0) - (data[0]?.date ?? 0);
  return (
    <Stack gap={4} className="bordered-light" p="sm" bdrs="md">
      <Group gap="xs" wrap="nowrap">
        <Text fw={500} style={{ textWrap: "nowrap" }}>
          {label}
        </Text>
        {name && (
          <Text c="dimmed" size="sm" truncate title={name}>
            {name}
          </Text>
        )}
      </Group>
      <ResponsiveContainer width="100%" height={140}>
        <LineChart
          data={data}
          margin={{ top: 5, right: 5, bottom: 0, left: 0 }}
        >
          <CartesianGrid
            strokeDasharray="3 3"
            stroke="rgba(255,255,255,0.07)"
            vertical={false}
          />
          <XAxis
            dataKey="date"
            type="number"
            domain={["dataMin", "dataMax"]}
            tickFormatter={(ts: number) => fmtChartTime(ts, timeDiff)}
            tick={{ fontSize: 10, fill: "var(--mantine-color-dimmed)" }}
            axisLine={false}
            tickLine={false}
            minTickGap={60}
          />
          <YAxis
            tickFormatter={(value: number) => fmtStatTick(type, value)}
            tick={{ fontSize: 10, fill: "var(--mantine-color-dimmed)" }}
            axisLine={false}
            tickLine={false}
            width={42}
            domain={[0, 100]}
          />
          <Tooltip
            {...CHART_TOOLTIP}
            formatter={(value) => [fmtStatValue(type, Number(value)), label]}
          />
          <Line
            type="monotone"
            dataKey="value"
            stroke={color}
            strokeWidth={2}
            dot={loneDot}
            activeDot={{ r: 3 }}
            isAnimationActive={false}
          />
        </LineChart>
      </ResponsiveContainer>
    </Stack>
  );
}
