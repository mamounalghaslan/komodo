import {
  readQueryOptions,
  requestErrorMessage,
  useDebouncedTermSearch,
  useIsAuthenticated,
  useRead,
  useSetTitle,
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
  Button,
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
import { Types } from "tegu_client";
import { ChartLine } from "lucide-react";
import { InfoCard, Page, SearchInput, Section } from "mogh_ui";
import {
  dataRuns,
  fmtChartTime,
  hasGpuStats,
  historicalRefetchMs,
  isDeviceStat,
  serverColorIndexes,
  StatType,
  statTypeName,
  statValue,
  withGaps,
} from "@/lib/stat-charts";
import {
  CHART_TOOLTIP,
  chartTick,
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
import { Link } from "react-router-dom";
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

/** Beyond this many series, lines become unreadable and colors would repeat. */
const MAX_CHART_SERVERS = SERIES_COLORS.length;

export default function Dashboard() {
  useSetTitle();

  // Server ids
  const [selectedServers, setSelectedServers] = useLocalStorage<string[]>({
    key: "stats.selected-servers.v1",
    defaultValue: [],
  });

  const { search, setSearch, terms } = useDebouncedTermSearch({
    localStorageKey: "stats.search.v1",
  });

  // Server side sort, passed up from the table.
  const [sortBy, setSortBy] = useLocalStorage<Types.ServerSortBy>({
    key: "stats.sort.v1",
    defaultValue: Types.ServerSortBy.LoadAverage,
  });

  const {
    data: serversData,
    isPending,
    error,
  } = useRead(
    "ListServers",
    {
      query: { terms },
      limit: 0,
      sort_by: sortBy,
      sort_desc: true,
    },
    { refetchInterval: 30_000, placeholderData: keepPreviousData },
  );
  // A stable empty list while loading, for the memos below.
  const servers = useMemo(() => serversData ?? [], [serversData]);

  // Whatever the search: it tells whether there are any, and gives each
  // its colour in the charts.
  const all = useRead("ListServers", { limit: 0 }).data;
  const allIds = useMemo(
    () => (all ?? servers).map(({ id }) => id),
    [all, servers],
  );

  const filteredServers = useMemo(
    () =>
      selectedServers.length
        ? servers.filter((server) => selectedServers.includes(server.name))
        : servers,
    [servers, selectedServers],
  );

  // Sorting by GPU is only offered when a Server has one.
  const anyGpu = servers.some(hasGpu);

  const Content = useMemo(() => {
    if (filteredServers.length === 0) return null;
    return (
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
        <HistoricalStats servers={filteredServers} allIds={allIds} />
      </>
    );
  }, [filteredServers, allIds]);

  return (
    <Page title="Dashboard" icon={ICONS.Dashboard} mb="30vh">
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
            ].map((s) => ({ value: s, label: SORT_LABELS[s] ?? s }))}
            allowDeselect={false}
            leftSection={
              <Text c="dimmed" size="sm" ml="2">
                Sort By:
              </Text>
            }
            leftSectionWidth={84}
            leftSectionPointerEvents="none"
          />
          <SearchInput value={search} onSearch={setSearch} />
        </Group>

        {Content ??
          (error && !serversData ? (
            <Text c="red">
              The servers could not be loaded: {requestErrorMessage(error)}
            </Text>
          ) : isPending ? (
            <Center h={200}>
              <Loader size="xl" aria-label="Loading the servers" />
            </Center>
          ) : all?.length === 0 ? (
            <NoServers />
          ) : (
            // The search and the filter are kept between visits.
            <Group>
              <Text c="dimmed">No server matches the search and filter.</Text>
              <Button
                size="xs"
                onClick={() => {
                  setSearch("");
                  setSelectedServers([]);
                }}
              >
                Show all servers
              </Button>
            </Group>
          ))}
      </Stack>
    </Page>
  );
}

const SORT_LABELS: { [sort in Types.ServerSortBy]?: string } = {
  [Types.ServerSortBy.LoadAverage]: "Load Average",
  [Types.ServerSortBy.Cpu]: "CPU",
  [Types.ServerSortBy.Gpu]: "GPU",
};

function NoServers() {
  return (
    <Stack align="flex-start">
      <Text c="dimmed">
        No servers yet. Add the first one in the settings: you get a key and the
        settings for its agent.
      </Text>
      <Button
        component={Link}
        to="/settings?tab=Servers"
        leftSection={<ICONS.Server size="1rem" />}
      >
        Settings &gt; Servers
      </Button>
    </Stack>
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
  const offlineCount = servers.length - okCount - disabledCount;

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
  // The same as in the table: a value has one colour on the page.
  const thresholds = serverThresholds(undefined, diskLimits);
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
            <b>{okCount}</b> of <b>{servers.length}</b> online
          </Text>
          <Group gap="md">
            {offlineCount > 0 && (
              <Text c="red" size="sm">
                {offlineCount} offline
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
              Average across <b>{stats.length}</b> online server
              {stats.length === 1 ? "" : "s"}
            </>
          }
          percentage={cpu}
          warning={thresholds.cpuWarning}
          critical={thresholds.cpuCritical}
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
          warning={thresholds.memWarning}
          critical={thresholds.memCritical}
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
          warning={thresholds.diskWarning}
          critical={thresholds.diskCritical}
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
  allIds,
}: {
  servers: Types.ServerListItem[];
  /** The ids of every server, also those searched or filtered away. */
  allIds: string[];
}) {
  const [granularity] = useStatsGranularity();
  const authenticated = useIsAuthenticated();

  const chartServers = servers
    // An offline one too: its line shows since when.
    .filter((server) => server.info.state !== Types.ServerState.Disabled)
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

  const colors = serverColorIndexes(
    allIds,
    chartServers.map(({ id }) => id),
    MAX_CHART_SERVERS,
  );
  const series = chartServers.map((server, i) => ({
    id: server.id,
    name: server.name,
    color: SERIES_COLORS[colors.get(server.id) ?? 0],
    stats: historicalQueries[i].data?.stats ?? [],
  }));
  const now = Math.max(
    0,
    ...historicalQueries.map(({ dataUpdatedAt }) => dataUpdatedAt),
  );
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
              now={now}
            />
          ))}
        </SimpleGrid>
      </Stack>
    </Section>
  );
}

/** The value of each Server with a record of that time, by id. */
type ChartRow = { date: number; [serverId: string]: number };

function MultiServerStatChart({
  type,
  icon,
  series: allSeries,
  isPending,
  now,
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
  /** When the records were last fetched. */
  now: number;
}) {
  const [granularity] = useStatsGranularity();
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
        : allSeries.filter(({ stats }) => stats.length > 0),
    [allSeries, isGpu],
  );
  // Timestamps are bucket-aligned to the granularity server side,
  // so records merge across servers by exact ts.
  const chartData = useMemo(() => {
    const byTs = new Map<number, ChartRow>();
    for (const { id, stats } of series) {
      for (const record of stats) {
        const entry = byTs.get(record.ts) ?? { date: record.ts };
        entry[id] = statValue(record, type);
        byTs.set(record.ts, entry);
      }
    }
    const rows = [...byTs.values()].sort((a, b) => a.date - b.date);
    // Also ends the chart now, when no server has records up to it.
    return withGaps(rows, granularity, now);
  }, [series, type, granularity, now]);

  // A line for each stretch a Server has records in: none is drawn
  // through an outage, while a single missed poll is bridged.
  const lines = useMemo(
    () =>
      series.flatMap(({ id, name, color, stats }) =>
        dataRuns(stats.map(({ ts }) => ts).reverse(), granularity).map(
          ([from, to], i) => ({
            key: `${id}-${i}`,
            name,
            color,
            // The legend names each Server once.
            first: i === 0,
            // One record alone makes no line.
            single: from === to,
            value: (row: ChartRow) =>
              row.date >= from && row.date <= to ? row[id] : undefined,
          }),
        ),
      ),
    [series, granularity],
  );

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
          {isLoadAvg ? "Load Average (1m)" : statTypeName(type)}
        </Text>
        {isDeviceStat(type) && (
          <Box ml="auto">
            <ExpandDeviceCharts type={type} groups={deviceGroups} now={now} />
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
              tick={chartTick(10)}
              axisLine={false}
              tickLine={false}
              minTickGap={60}
            />
            <YAxis
              tickFormatter={(value: number) => fmtStatTick(type, value)}
              tick={chartTick(10)}
              axisLine={false}
              tickLine={false}
              width={isNetwork ? 70 : 42}
              domain={isPercent ? [0, 100] : ["auto", "auto"]}
            />
            <Legend
              iconType="line"
              wrapperStyle={{ fontSize: 11, paddingTop: 4 }}
              // A server's name can be one word, wider than a phone.
              labelStyle={{ overflowWrap: "anywhere" }}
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
            {lines.map(({ key, name, color, first, single, value }) => (
              <Line
                key={key}
                type="monotone"
                name={name}
                dataKey={value}
                legendType={first ? undefined : "none"}
                stroke={color}
                strokeWidth={2}
                dot={single && { r: 1.5 }}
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
