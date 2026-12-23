import TagsFilter from "@/components/tags/filter";
import {
  readQueryOptions,
  useDebouncedTermSearch,
  useIsAuthenticated,
  useRead,
  useSetTitle,
  useTagsFilter,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import ResourceMultiSelector from "@/resources/multi-selector";
import {
  serverThresholds,
  useGlobalDiskLimits,
  useStatsGranularity,
} from "@/resources/server/hooks";
import StatsServerTable from "@/resources/server/table/stats";
import {
  Box,
  Center,
  Group,
  Loader,
  Select,
  SimpleGrid,
  Stack,
  Text,
} from "@mantine/core";
import { useLocalStorage } from "@mantine/hooks";
import { keepPreviousData, useQueries } from "@tanstack/react-query";
import { Types } from "komodo_client";
import { ChartLine } from "lucide-react";
import {
  fmtUpperCamelcase,
  InfoCard,
  Page,
  SearchInput,
  Section,
} from "mogh_ui";
import {
  fmtChartTime,
  hasGpuStats,
  historicalRefetchMs,
  isDeviceStat,
  StatType,
  statValue,
} from "@/lib/stat-charts";
import {
  CHART_TOOLTIP,
  fmtStatTick,
  fmtStatValue,
  GranularitySelect,
  isGpuStat,
  isNetworkStat,
  SERIES_COLORS,
  statTypes,
} from "@/resources/server/stats/charts";
import { ExpandDeviceCharts } from "@/resources/server/stats/device-charts";
import { DeviceStatIcon } from "@/resources/server/stats/devices";
import { StatBar } from "mogh_ui";
import { usagePercent } from "@/lib/stats";
import { ReactNode, useMemo } from "react";
import {
  CartesianGrid,
  Legend,
  Line,
  LineChart,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

/**
 * The per-server chart series colors. Assigned by position in the full
 * server list, so filtering never repaints the remaining servers.
 */
const SERVER_COLORS = SERIES_COLORS;

/** Beyond this many series, lines become unreadable and colors would repeat. */
const MAX_CHART_SERVERS = SERVER_COLORS.length;

export default function Stats() {
  useSetTitle("Stats");

  // Server ids
  const [selectedServers, setSelectedServers] = useLocalStorage<string[]>({
    key: "stats.selected-servers.v1",
    defaultValue: [],
  });

  const { search, setSearch, terms } = useDebouncedTermSearch({
    localStorageKey: "stats.search.v1",
  });
  const tags = useTagsFilter();

  // Server side sort, passed up from the table.
  const [sortBy, setSortBy] = useLocalStorage<Types.ServerSortBy>({
    key: "stats.sort.v1",
    defaultValue: Types.ServerSortBy.LoadAverage,
  });

  const serversData = useRead(
    "ListServers",
    {
      query: { terms, tags },
      limit: 0,
      sort_by: sortBy,
      sort_desc: true,
    },
    { refetchInterval: 30_000, placeholderData: keepPreviousData },
  ).data;
  // A stable empty list while loading, for the memos below.
  const servers = useMemo(() => serversData ?? [], [serversData]);

  // Stable color per server, keyed on the full (unfiltered) list
  // so the assignment survives filtering.
  const serverColors = useMemo(() => {
    const colors = new Map<string, string>();
    servers.forEach((server, i) =>
      colors.set(server.id, SERVER_COLORS[i % SERVER_COLORS.length]),
    );
    return colors;
  }, [servers]);

  const filteredServers = useMemo(
    () =>
      selectedServers.length
        ? servers.filter((server) => selectedServers.includes(server.name))
        : servers,
    [servers, selectedServers],
  );

  // Sorting by GPU is only offered when a Server has one.
  const anyGpu = servers.some(hasGpu);

  const Content = useMemo(
    () =>
      servers.length === 0 ? (
        <Text c="dimmed">No Servers found.</Text>
      ) : (
        <>
          <CurrentStatsSummary servers={filteredServers} />
          <Section title="Servers" icon={<ICONS.Server size="1.3rem" />}>
            {/* Every server in view: the page scrolls, not the table. */}
            <StatsServerTable
              resources={filteredServers}
              disableSorting
              mah="none"
            />
          </Section>
          <HistoricalStats
            servers={filteredServers}
            serverColors={serverColors}
          />
        </>
      ),
    [servers, filteredServers, serverColors],
  );

  return (
    <Page
      title="Stats"
      icon={ICONS.Stats}
      description="System stats across all servers."
      mb="30vh"
    >
      <Stack gap="xl">
        <Group w={{ base: "100%", xs: "fit-content" }}>
          <ResourceMultiSelector
            type="Server"
            value={selectedServers}
            onChange={setSelectedServers}
          />
          <Select
            value={sortBy}
            onChange={(s) => setSortBy(s ?? Types.ServerSortBy.LoadAverage)}
            data={[
              Types.ServerSortBy.LoadAverage,
              Types.ServerSortBy.Cpu,
              Types.ServerSortBy.Memory,
              Types.ServerSortBy.Disk,
              Types.ServerSortBy.Network,
              ...(anyGpu || sortBy === Types.ServerSortBy.Gpu
                ? [Types.ServerSortBy.Gpu]
                : []),
            ].map((s) => ({ value: s, label: fmtUpperCamelcase(s) }))}
            allowDeselect={false}
            leftSection={
              <Text c="dimmed" size="sm" ml="2">
                Sort By:
              </Text>
            }
            leftSectionWidth={64}
            leftSectionPointerEvents="none"
          />
          <SearchInput value={search} onSearch={setSearch} />
          <TagsFilter />
        </Group>

        {Content}
      </Stack>
    </Page>
  );
}

function hasGpu(server: Types.ServerListItem) {
  return (server.info.stats?.gpu_count ?? 0) > 0;
}

function CurrentStatsSummary({ servers }: { servers: Types.ServerListItem[] }) {
  const okCount = servers.filter(
    (server) => server.info.state === Types.ServerState.Ok,
  ).length;
  const disabledCount = servers.filter(
    (server) => server.info.state === Types.ServerState.Disabled,
  ).length;
  const unreachableCount = servers.length - okCount - disabledCount;

  // The list items already carry the latest stats,
  // no per server stats queries needed.
  const stats = servers.flatMap((server) => server.info.stats ?? []);
  // Unknown (N/A) without a reachable server, not a healthy 0 %.
  const cpu =
    stats.length > 0
      ? stats.reduce((acc, s) => acc + s.cpu_perc, 0) / stats.length
      : undefined;
  const memUsed = stats.reduce((acc, s) => acc + s.mem_used_gb, 0);
  const memTotal = stats.reduce((acc, s) => acc + s.mem_total_gb, 0);
  const diskUsed = stats.reduce((acc, s) => acc + s.disk_used_gb, 0);
  const diskTotal = stats.reduce((acc, s) => acc + s.disk_total_gb, 0);
  // Each Server's usage is the average of its GPUs:
  // weighted by their number, this is the average of every GPU.
  const gpuCount = stats.reduce((acc, s) => acc + (s.gpu_count ?? 0), 0);
  const gpu =
    gpuCount > 0
      ? stats.reduce(
          (acc, s) => acc + (s.gpu_perc ?? 0) * (s.gpu_count ?? 0),
          0,
        ) / gpuCount
      : undefined;
  const gpuMemUsed = stats.reduce(
    (acc, s) => acc + (s.gpu_mem_used_gb ?? 0),
    0,
  );
  const gpuMemTotal = stats.reduce(
    (acc, s) => acc + (s.gpu_mem_total_gb ?? 0),
    0,
  );

  const diskLimits = useGlobalDiskLimits();
  // Each disk / GPU, by server.
  const deviceGroups = servers.map((server) => ({
    id: server.id,
    name: server.name,
    stats: server.info.stats,
    ...serverThresholds(server, diskLimits),
  }));

  return (
    <Section>
      <Group align="stretch">
        <InfoCard
          title="Servers"
          info={<ICONS.Server size="1.3rem" />}
          w={{ base: "100%", lg: 300 }}
          gap="0.2rem"
          justify="space-between"
        >
          <Text c="dimmed" size="sm">
            <b>{okCount}</b> of <b>{servers.length}</b> reachable
          </Text>
          <Group gap="md">
            {unreachableCount > 0 && (
              <Text c="red" size="sm">
                {unreachableCount} unreachable
              </Text>
            )}
            {disabledCount > 0 && (
              <Text c="dimmed" size="sm">
                {disabledCount} disabled
              </Text>
            )}
          </Group>
        </InfoCard>
        <StatBar
          title="CPU Usage"
          icon={<ICONS.Cpu size="1.3rem" />}
          description={
            <>
              Average across <b>{stats.length}</b> reachable server
              {stats.length === 1 ? "" : "s"}
            </>
          }
          percentage={cpu}
          warning={75}
          critical={90}
        />
        <StatBar
          title="Memory Usage"
          icon={<ICONS.Memory size="1.3rem" />}
          description={
            memTotal > 0 && (
              <>
                <b>{memUsed.toFixed(1)} GB</b> of{" "}
                <b>{memTotal.toFixed(1)} GB</b> in use
              </>
            )
          }
          percentage={usagePercent(memUsed, memTotal)}
          warning={75}
          critical={90}
        />
        <StatBar
          title="Disk Usage"
          icon={<DeviceStatIcon type="Disk" groups={deviceGroups} />}
          description={
            diskTotal > 0 && (
              <>
                <b>{diskUsed.toFixed(1)} GB</b> of{" "}
                <b>{diskTotal.toFixed(1)} GB</b> in use
              </>
            )
          }
          percentage={usagePercent(diskUsed, diskTotal)}
          warning={75}
          critical={90}
        />
        {/* Only with a GPU. No thresholds: a busy GPU is a GPU in use. */}
        {gpuCount > 0 && (
          <>
            <StatBar
              title="GPU Usage"
              icon={<DeviceStatIcon type="Gpu" groups={deviceGroups} />}
              description={
                <>
                  Average across <b>{gpuCount}</b> GPU
                  {gpuCount === 1 ? "" : "s"}
                </>
              }
              percentage={gpu}
              warning={undefined}
              critical={undefined}
            />
            <StatBar
              title="GPU Memory"
              icon={<DeviceStatIcon type="Gpu Memory" groups={deviceGroups} />}
              description={
                gpuMemTotal > 0 && (
                  <>
                    <b>{gpuMemUsed.toFixed(1)} GB</b> of{" "}
                    <b>{gpuMemTotal.toFixed(1)} GB</b> in use
                  </>
                )
              }
              percentage={usagePercent(gpuMemUsed, gpuMemTotal)}
              warning={undefined}
              critical={undefined}
            />
          </>
        )}
      </Group>
    </Section>
  );
}

function HistoricalStats({
  servers,
  serverColors,
}: {
  servers: Types.ServerListItem[];
  serverColors: Map<string, string>;
}) {
  const [granularity] = useStatsGranularity();
  const authenticated = useIsAuthenticated();

  const chartServers = servers
    .filter((server) => server.info.state === Types.ServerState.Ok)
    .slice(0, MAX_CHART_SERVERS);

  // Each like `useRead`: held while the token is doubted, and a 401
  // doubts it for the others (they were sent with the dead token every
  // few seconds, counting against Core's auth rate limit).
  const historicalQueries = useQueries({
    queries: chartServers.map((server) =>
      readQueryOptions(
        "GetHistoricalServerStats",
        { server: server.id, granularity },
        authenticated,
        { refetchInterval: historicalRefetchMs(granularity) },
      ),
    ),
  });

  const series = chartServers.map((server, i) => ({
    id: server.id,
    name: server.name,
    color: serverColors.get(server.id) ?? SERVER_COLORS[0],
    stats: historicalQueries[i].data?.stats ?? [],
  }));
  const isPending = historicalQueries.some((query) => query.isPending);
  // The GPU charts only when a charted Server has GPU stats.
  const withGpu = series.some(({ stats }) => stats.some(hasGpuStats));

  return (
    <Section
      withBorder
      title="Historical"
      icon={<ChartLine size="1.3rem" />}
      titleRight={
        <Group ml={{ sm: "xl" }}>
          <GranularitySelect />
        </Group>
      }
    >
      <Stack>
        {servers.length > MAX_CHART_SERVERS && (
          <Text c="dimmed" size="sm">
            Charting the first {MAX_CHART_SERVERS} of {servers.length} servers.
            Filter to specific Servers to compare the others.
          </Text>
        )}
        <SimpleGrid cols={{ base: 1, xl: 2 }} spacing="xl">
          {statTypes(withGpu).map(([type, icon]) => (
            <MultiServerStatChart
              key={type}
              type={type}
              icon={icon}
              series={series}
              isPending={isPending}
            />
          ))}
        </SimpleGrid>
      </Stack>
    </Section>
  );
}

function MultiServerStatChart({
  type,
  icon,
  series: allSeries,
  isPending,
}: {
  type: StatType;
  icon: ReactNode;
  series: {
    id: string;
    name: string;
    color: string;
    stats: Types.SystemStatsRecord[];
  }[];
  isPending: boolean;
}) {
  // The GPU charts plot the Servers with GPU stats (the others would
  // be a flat 0 % line each), and only their records which have them.
  const isGpu = isGpuStat(type);
  const series = useMemo(
    () =>
      isGpu
        ? allSeries
            .map((server) => ({
              ...server,
              stats: server.stats.filter(hasGpuStats),
            }))
            .filter(({ stats }) => stats.length > 0)
        : allSeries,
    [allSeries, isGpu],
  );
  // Timestamps are bucket-aligned to the granularity server side,
  // so records merge across servers by exact ts.
  const chartData = useMemo(() => {
    const byTs = new Map<number, Record<string, number>>();
    for (const { name, stats } of series) {
      for (const record of stats) {
        const entry = byTs.get(record.ts) ?? { date: record.ts };
        entry[name] = statValue(record, type);
        byTs.set(record.ts, entry);
      }
    }
    return [...byTs.values()].sort((a, b) => a.date - b.date);
  }, [series, type]);

  // Oldest first. For the popup with a chart for each disk / GPU.
  const deviceGroups = useMemo(
    () =>
      series.map(({ id, name, color, stats }) => ({
        id,
        name,
        color,
        records: [...stats].reverse(),
      })),
    [series],
  );

  const minTime = chartData[0]?.date ?? 0;
  const maxTime = chartData[chartData.length - 1]?.date ?? 0;
  const timeDiff = maxTime - minTime;

  const isNetwork = isNetworkStat(type);
  const isLoadAvg = type === "Load Average";
  const isPercent = !isNetwork && !isLoadAvg;

  return (
    <Stack gap={4} className="bordered-light" p="md" bdrs="md">
      <Group gap="xs">
        {icon}
        <Text fz="xl" fw={500}>
          {isLoadAvg ? "Load Average (1m)" : type}
        </Text>
        {isDeviceStat(type) && (
          <Box ml="auto">
            <ExpandDeviceCharts type={type} groups={deviceGroups} />
          </Box>
        )}
      </Group>
      {isPending ? (
        <Center h={200}>
          <Loader size="xl" />
        </Center>
      ) : (
        <ResponsiveContainer width="100%" height={200}>
          <LineChart
            data={chartData}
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
              width={isNetwork ? 70 : 42}
              domain={isPercent ? [0, 100] : ["auto", "auto"]}
            />
            <Legend
              iconType="line"
              wrapperStyle={{ fontSize: 11, paddingTop: 4 }}
            />
            <Tooltip
              {...CHART_TOOLTIP}
              // List the busiest server first.
              itemSorter={(item) => -Number(item.value)}
              formatter={(value, name) => [
                fmtStatValue(type, Number(value)),
                name,
              ]}
            />
            {series.map(({ name, color }) => (
              <Line
                key={name}
                type="monotone"
                dataKey={name}
                stroke={color}
                strokeWidth={2}
                dot={false}
                activeDot={{ r: 3 }}
                connectNulls
                isAnimationActive={false}
              />
            ))}
          </LineChart>
        </ResponsiveContainer>
      )}
    </Stack>
  );
}
