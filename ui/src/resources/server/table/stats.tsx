import ResourceDataTable from "@/resources/data-table";
import ResourceLink from "@/resources/link";
import { DataTableFeatures, fmtRateBytes, SortableHeader } from "mogh_ui";
import { ColumnDef } from "@tanstack/react-table";
import { BoxProps, Group, Text } from "@mantine/core";
import { Types } from "tegu_client";
import { useServerThresholds } from "@/resources/server/hooks";
import { StatCell } from "mogh_ui";
import { DiskCell, GpuCell } from "./device-cells";
import { ICONS } from "@/lib/icons";
import { useRead } from "@/lib/hooks";
import { fmtBytes } from "@/lib/disk";
import { cleanupLink } from "@/lib/links";
import { Link } from "react-router-dom";

const SORT_KEYS = [
  "Name",
  "Cpu",
  "Memory",
  "Disk",
  "Gpu",
  "LoadAverage",
  "Network",
];

export default function StatsServerTable({
  resources,
  onServerSort,
  disableSorting,
  ...boxProps
}: {
  resources: Types.ServerListItem[];
  /** When provided, sorting is handled server side,
   * and sort updates are passed to this callback. */
  onServerSort?: (sort: { sort_by?: string; sort_desc?: boolean }) => void;
  disableSorting?: boolean;
} & BoxProps) {
  const scans = useRead("ListDiskScanSummaries", {}).data;
  // The GPU column only when a listed Server has one.
  const gpuColumn: ColumnDef<
    DataTableFeatures,
    Types.ServerListItem,
    unknown
  >[] = resources.some((server) => (server.info.stats?.gpu_count ?? 0) > 0)
    ? [
        {
          id: "Gpu",
          accessorKey: "id",
          enableSorting: !!onServerSort,
          header: ({ column }) => (
            <SortableHeader
              column={column}
              title="GPU"
              disabled={disableSorting}
            />
          ),
          cell: ({ row }) => <GpuCell server={row.original} />,
        },
      ]
    : [];
  return (
    <ResourceDataTable
      {...boxProps}
      sortKeys={SORT_KEYS}
      onServerSort={onServerSort}
      // Descending first (highest usage on top), the applied
      // direction must match the header indicator.
      sortDescFirst
      tableKey="monitoring-server-table"
      resources={resources}
      columns={[
        {
          id: "Name",
          accessorKey: "name",
          header: ({ column }) => (
            <SortableHeader
              column={column}
              title="Name"
              disabled={disableSorting}
            />
          ),
          cell: ({ row }) => <ServerNameCell server={row.original} />,
        },
        {
          id: "Cpu",
          accessorKey: "id",
          // The stats are fetched per row on the client,
          // sorting is only available server side.
          enableSorting: !!onServerSort,
          header: ({ column }) => (
            <SortableHeader
              column={column}
              title="CPU"
              disabled={disableSorting}
            />
          ),
          cell: ({ row }) => <CpuCell server={row.original} />,
        },
        {
          id: "Memory",
          accessorKey: "id",
          enableSorting: !!onServerSort,
          header: ({ column }) => (
            <SortableHeader
              column={column}
              title="Memory"
              disabled={disableSorting}
            />
          ),
          cell: ({ row }) => <MemCell server={row.original} />,
        },
        {
          id: "Disk",
          accessorKey: "id",
          enableSorting: !!onServerSort,
          header: ({ column }) => (
            <SortableHeader
              column={column}
              title="Disk"
              disabled={disableSorting}
            />
          ),
          cell: ({ row }) => <DiskCell server={row.original} />,
        },
        {
          header: "Cleanup",
          cell: ({ row }) => (
            <CleanupCell scans={scans} server={row.original} />
          ),
        },
        ...gpuColumn,
        {
          id: "LoadAverage",
          accessorKey: "id",
          enableSorting: !!onServerSort,
          header: ({ column }) => (
            <SortableHeader
              column={column}
              title="Load Avg"
              disabled={disableSorting}
            />
          ),
          cell: ({ row }) => <LoadAvgCell server={row.original} />,
        },
        {
          id: "Network",
          accessorKey: "id",
          enableSorting: !!onServerSort,
          header: ({ column }) => (
            <SortableHeader
              column={column}
              title="Net"
              disabled={disableSorting}
            />
          ),
          cell: ({ row }) => <NetCell server={row.original} />,
        },
      ]}
    />
  );
}

/** Offline shows with the name: there is no Status column. */
export function ServerNameCell({ server }: { server: Types.ServerListItem }) {
  if (server.info.state === Types.ServerState.Ok) {
    return <ResourceLink type="Server" id={server.id} />;
  }
  const disabled = server.info.state === Types.ServerState.Disabled;
  return (
    <Group
      gap="xs"
      wrap="nowrap"
      c={disabled ? "dimmed" : "red"}
      renderRoot={(props) => <Link to={`/servers/${server.id}`} {...props} />}
      // Not a click on the row it is in.
      onClick={(e) => e.stopPropagation()}
    >
      <ICONS.Server size="1rem" />
      <Text className="hover-underline">{server.name}</Text>
      <Text size="sm" fw={600}>
        {disabled ? "Disabled" : "Offline"}
      </Text>
    </Group>
  );
}

/** What the server's last scan says can be freed. */
function CleanupCell({
  scans,
  server,
}: {
  /** Undefined while they load. */
  scans: Types.DiskScanSummary[] | undefined;
  server: Types.ServerListItem;
}) {
  if (!scans) return null;
  // Null without a good scan.
  const bytes =
    scans.find((scan) => scan.server_id === server.id)?.bytes ?? undefined;
  return (
    <Text
      c={bytes === undefined ? "dimmed" : undefined}
      className="hover-underline"
      style={{ textWrap: "nowrap" }}
      renderRoot={(props) => <Link to={cleanupLink(server.name)} {...props} />}
    >
      {bytes === undefined ? "Not scanned" : fmtBytes(bytes)}
    </Text>
  );
}

/** Short bars, to leave the width to the disks and GPUs. */
const BAR_WIDTH = 80;

/**
 * And no more room between number and bar than "100.0%" needs, or the
 * GPU percentages end up off the side of a 1440 px screen.
 */
const NARROW = {
  gap: 6,
  textProps: { w: "6ch", style: { textWrap: "nowrap" } },
} as const;

function CpuCell({ server }: { server: Types.ServerListItem }) {
  const stats = server.info.stats;
  const cpu = stats?.cpu_perc ?? 0;
  const { cpuWarning: warning, cpuCritical: critical } = useServerThresholds(
    server.id,
  );
  const intent: "Good" | "Warning" | "Critical" =
    cpu < warning ? "Good" : cpu < critical ? "Warning" : "Critical";
  return (
    <StatCell
      value={stats ? cpu : undefined}
      intent={intent}
      barProps={{ value: cpu, w: BAR_WIDTH }}
      {...NARROW}
    />
  );
}

function MemCell({ server }: { server: Types.ServerListItem }) {
  const stats = server.info.stats;
  const used = stats?.mem_used_gb ?? 0;
  const total = stats?.mem_total_gb ?? 0;
  const perc = total > 0 ? (used / total) * 100 : 0;
  const { memWarning: warning, memCritical: critical } = useServerThresholds(
    server.id,
  );
  const intent: "Good" | "Warning" | "Critical" =
    perc < warning ? "Good" : perc < critical ? "Warning" : "Critical";
  return (
    <StatCell
      value={stats ? perc : undefined}
      intent={intent}
      barProps={{ value: perc, w: BAR_WIDTH }}
      {...NARROW}
    />
  );
}

function LoadAvgCell({ server }: { server: Types.ServerListItem }) {
  const stats = server.info.stats;
  const one = stats?.load_average?.one;
  const five = stats?.load_average?.five;
  const fifteen = stats?.load_average?.fifteen;
  const logicalCores = server.info.logical_core_count;
  const physicalCores = server.info.core_count;
  return (
    <Group gap="xs" wrap="nowrap">
      <Group gap="0.2rem" wrap="nowrap">
        <Text c="dimmed" size="sm">
          1m
        </Text>
        <Text c={one !== undefined ? undefined : "dimmed"}>
          {one !== undefined ? one.toFixed(2) : "N/A"}
        </Text>
      </Group>
      <Group gap="0.2rem" wrap="nowrap">
        <Text c="dimmed" size="sm">
          5m
        </Text>
        <Text c={five !== undefined ? undefined : "dimmed"}>
          {five !== undefined ? five.toFixed(2) : "N/A"}
        </Text>
      </Group>
      <Group gap="0.2rem" wrap="nowrap">
        <Text c="dimmed" size="sm">
          15m
        </Text>
        <Text c={fifteen !== undefined ? undefined : "dimmed"}>
          {fifteen !== undefined ? fifteen.toFixed(2) : "N/A"}
        </Text>
      </Group>
      {logicalCores && (
        <Text c="dimmed" size="sm">
          {logicalCores} / {physicalCores} Core{logicalCores === 1 ? "" : "s"}
        </Text>
      )}
    </Group>
  );
}

function NetCell({ server }: { server: Types.ServerListItem }) {
  const stats = server.info.stats;
  const ingress = stats?.network_ingress_bytes ?? 0;
  const egress = stats?.network_egress_bytes ?? 0;
  if (!stats) {
    return <Text c="dimmed">N/A</Text>;
  }
  return (
    <Text style={{ textWrap: "nowrap" }}>{fmtRateBytes(ingress + egress)}</Text>
  );
}
