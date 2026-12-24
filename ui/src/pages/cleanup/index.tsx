import DiskCleanup from "@/components/disk-cleanup";
import { KindIcon, Risk } from "@/components/disk-cleanup/item";
import ScansError from "@/components/scans-error";
import {
  changeSelection,
  DiskItemGroup,
  fmtBytes,
  fmtDaysAgo,
  groupItems,
  mayFreeLess,
  planCleanup,
  RowSelection,
  selectedRows,
  ServerCleanup,
} from "@/lib/disk";
import { useDiskScan } from "@/lib/disk-scan";
import { useRead, useSetTitle } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import ResourceLink from "@/resources/link";
import {
  Box,
  Button,
  Group,
  SegmentedControl,
  Stack,
  Text,
} from "@mantine/core";
import { Types } from "tegu_client";
import { DataTable, Page, Section, SortableHeader } from "mogh_ui";
import { SetStateAction, useCallback, useMemo, useState } from "react";
import { useSearchParams } from "react-router-dom";
import ScanHistory from "./history";
import ScanControl from "./scan-control";
import ServerTable, { CleanupServer, useCleanupServers } from "./server-table";

type KindFilter = "all" | "container" | "image" | "volume" | "cache";

const KIND_FILTERS: { value: KindFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "container", label: "Stopped containers" },
  { value: "image", label: "Unused images" },
  { value: "volume", label: "Unattached volumes" },
  { value: "cache", label: "Build and CI cache" },
];

/** For long texts: the cells of a table don't wrap by themselves. */
const WRAP = { textWrap: "wrap", overflowWrap: "break-word" } as const;

const FILTER_OF_KIND = {
  [Types.DiskItemKind.Container]: "container",
  [Types.DiskItemKind.Image]: "image",
  [Types.DiskItemKind.Volume]: "volume",
  [Types.DiskItemKind.BuildCache]: "cache",
  [Types.DiskItemKind.CiCache]: "cache",
} satisfies { [kind in Types.DiskItemKind]: KindFilter };

/** What Docker keeps on the servers without using it, to delete it. */
export default function Cleanup() {
  useSetTitle("Cleanup");
  const [params, setParams] = useSearchParams();
  const setServer = (server: string | undefined) =>
    setParams(server ? { server } : {});
  const { servers, scansError } = useCleanupServers();
  const scans = useRead("ListLatestDiskScans", {}).data;
  const diskScan = useDiskScan();

  const name = params.get("server") ?? undefined;
  const chosen = servers?.find(({ server }) => server.name === name);
  const scan = ({ server }: CleanupServer) => diskScan.scan([server.id]);

  return (
    <Page
      title="Cleanup"
      icon={ICONS.Prune}
      description="What Docker keeps on each server that nothing is using."
      oppositeTitle={
        <ScanControl
          servers={name ? chosen && [chosen] : servers}
          loading={!servers}
          diskScan={diskScan}
        />
      }
      mb="30vh"
    >
      <Stack gap="xl">
        <ScansError error={scansError} />
        <ServerTable
          servers={servers}
          chosen={name}
          choose={setServer}
          scan={scan}
          diskScan={diskScan}
        />
        <Found
          scans={scans}
          servers={servers}
          // The server is known by its name only when all are loaded.
          loading={!servers}
          server={name}
          serverId={chosen?.server.id}
          clearServer={() => setServer(undefined)}
        />
        <ScanHistory />
      </Stack>
    </Page>
  );
}

/** What the last scans found, to select from. */
function Found({
  scans,
  servers = [],
  loading,
  server,
  serverId,
  clearServer,
}: {
  /** Undefined while they load, or if they can't be loaded. */
  scans: Types.DiskScan[] | undefined;
  servers: CleanupServer[] | undefined;
  loading: boolean;
  /** The name of the chosen server. */
  server: string | undefined;
  serverId: string | undefined;
  clearServer: () => void;
}) {
  const [kind, setKind] = useState<KindFilter>("all");
  // The rows selected by hand, see changeSelection.
  const [selected, setSelected] = useState<RowSelection>({});
  // What is being confirmed or deleted.
  const [cleaning, setCleaning] = useState<ServerCleanup[]>();

  const rows = useMemo(() => groupItems(scans ?? []), [scans]);
  const shown = useMemo(
    () =>
      rows
        .filter(
          (row) =>
            (!server || row.server_id === serverId) &&
            (kind === "all" || FILTER_OF_KIND[row.kind] === kind),
        )
        .sort((a, b) => b.bytes - a.bytes),
    [rows, server, serverId, kind],
  );
  /** Why nothing can be deleted on a server, by its id. */
  const unreachable = useMemo(
    () =>
      new Map(
        servers.flatMap(({ server: { id, info } }) =>
          info.state === Types.ServerState.Ok
            ? []
            : [
                [
                  id,
                  info.state === Types.ServerState.Disabled
                    ? "Disabled"
                    : "Offline",
                ] as const,
              ],
        ),
      ),
    [servers],
  );
  // Only of rows in view: a filter must not leave hidden ones selected.
  const planOf = useCallback(
    (selected: RowSelection) =>
      planCleanup(
        shown.filter(
          ({ id, server_id }) => selected[id] && !unreachable.has(server_id),
        ),
        scans ?? [],
      ),
    [shown, scans, unreachable],
  );
  const plan = useMemo(() => planOf(selected), [planOf, selected]);
  const shownSelected = useMemo(() => selectedRows(shown, plan), [shown, plan]);
  const setShownSelected = (change: SetStateAction<RowSelection>) =>
    setSelected((selected) => {
      const before = selectedRows(shown, planOf(selected));
      const next = typeof change === "function" ? change(before) : change;
      return changeSelection(rows, selected, before, next);
    });

  const containerNames = useMemo(() => {
    const names = new Map<string, string>();
    for (const { scan_id, kind, items } of rows) {
      if (kind !== Types.DiskItemKind.Container) continue;
      for (const { id, name } of items) {
        names.set(`${scan_id} ${id}`, name || id);
      }
    }
    return names;
  }, [rows]);
  /** The containers which only go with a selected image. */
  const added = useMemo(
    () =>
      new Set(
        plan.flatMap(({ scan_id, added }) =>
          added.map(({ id }) => `${scan_id} ${id}`),
        ),
      ),
    [plan],
  );

  const items = plan.flatMap(({ items }) => items);
  const bytes = items.reduce((sum, item) => sum + (item.bytes ?? 0), 0);

  return (
    <Section
      titleNode={
        <Text fz="h3" className="long-names">
          Found on {server ?? "all servers"}
        </Text>
      }
      icon={<ICONS.Search size="1.2rem" />}
    >
      <Group justify="space-between">
        <Group maw="100%">
          <SegmentedControl
            maw="100%"
            styles={{ root: { flexWrap: "wrap" } }}
            value={kind}
            onChange={(kind) => setKind(kind as KindFilter)}
            data={KIND_FILTERS}
          />
          {server && (
            <Button
              variant="subtle"
              rightSection={<ICONS.Clear size="1rem" />}
              onClick={clearServer}
            >
              {server}
            </Button>
          )}
        </Group>
        <Button
          variant="filled"
          color="red"
          leftSection={<ICONS.Delete size="1rem" />}
          disabled={!items.length}
          onClick={() => setCleaning(plan)}
        >
          {items.length
            ? `Delete ${items.length} selected, frees ${mayFreeLess(plan) ? "up to " : ""}${fmtBytes(bytes)}`
            : "Delete selected"}
        </Button>
      </Group>
      {["Offline", "Disabled"].map((reason) => {
        const names = servers
          .filter(
            ({ server: { id, name } }) =>
              unreachable.get(id) === reason && (!server || server === name),
          )
          .map(({ server }) => server.name);
        return (
          names.length > 0 && (
            <Text key={reason} c="dimmed" size="sm">
              {reason}, so nothing can be deleted there: {names.join(", ")}
            </Text>
          )
        );
      })}
      <DataTable
        tableKey="cleanup-items"
        tableProps={{ className: "narrow-headers" }}
        mah="none"
        data={shown}
        loading={loading}
        noResults={
          <Text c="dimmed">
            {!scans
              ? "Unknown"
              : scans.some((scan) => !server || scan.server_id === serverId)
                ? "Nothing found"
                : "Not scanned"}
          </Text>
        }
        selectOptions={{
          selectKey: ({ id }) => id,
          state: [shownSelected, setShownSelected],
          canSelectRow: ({ original }) => !unreachable.has(original.server_id),
        }}
        columns={[
          {
            accessorKey: "name",
            header: ({ column }) => (
              <SortableHeader column={column} title="Item" />
            ),
            cell: ({ row }) => (
              <ItemCell
                row={row.original}
                containerNames={containerNames}
                added={
                  shownSelected[row.original.id]
                    ? 0
                    : row.original.items.filter(({ id }) =>
                        added.has(`${row.original.scan_id} ${id}`),
                      ).length
                }
              />
            ),
          },
          !server && {
            accessorKey: "server_name",
            header: ({ column }) => (
              <SortableHeader column={column} title="Server" />
            ),
            cell: ({ row }) => (
              <ResourceLink type="Server" id={row.original.server_id} />
            ),
          },
          {
            accessorKey: "project",
            header: ({ column }) => (
              <SortableHeader column={column} title="Project" />
            ),
            cell: ({ row }) =>
              row.original.project ? (
                <Text maw={200} style={WRAP}>
                  {row.original.project}
                </Text>
              ) : (
                <Text c="dimmed">None</Text>
              ),
          },
          {
            accessorKey: "bytes",
            header: ({ column }) => (
              <SortableHeader column={column} title="Size" sortDescFirst />
            ),
            cell: ({ row }) => <Text>{fmtBytes(row.original.bytes)}</Text>,
          },
          {
            accessorKey: "last_used_at",
            header: ({ column }) => (
              <SortableHeader column={column} title="Last used" />
            ),
            cell: ({ row: { original: row } }) => (
              <Text c={row.last_used_at ? undefined : "dimmed"}>
                {fmtDaysAgo(row.last_used_at)}
              </Text>
            ),
          },
          {
            header: "If deleted",
            cell: ({ row }) => (
              // Its text wraps, but not to a word a line.
              <Box miw={190}>
                <Risk item={row.original.items[0]} />
              </Box>
            ),
          },
        ]}
      />
      {cleaning && (
        <DiskCleanup
          plan={cleaning}
          close={() => setCleaning(undefined)}
          onStarted={() => setSelected({})}
        />
      )}
    </Section>
  );
}

function ItemCell({
  row,
  containerNames,
  added,
}: {
  row: DiskItemGroup;
  containerNames: Map<string, string>;
  /** How many of its containers go with an image, when not all do. */
  added: number;
}) {
  const [item] = row.items;
  const tags = item.tags?.slice(1) ?? [];
  const users = (item.blocked_by ?? []).map(
    (id) => containerNames.get(`${row.scan_id} ${id}`) ?? id.slice(0, 12),
  );
  // Those of a project, unless its name says it already.
  const containers =
    row.kind === Types.DiskItemKind.Container
      ? row.items
          .map(({ name, id }) => name || id)
          .filter((n) => n !== row.name)
      : [];
  const more = [
    containers.length && firstOf(containers),
    tags.length && `Also tagged ${firstOf(tags)}`,
    users.length && `Used by stopped ${firstOf(users)}`,
    added && `${added} of these go with a selected image`,
  ].filter((text) => typeof text === "string");
  return (
    <Group gap="xs" wrap="nowrap">
      <KindIcon kind={row.kind} />
      <Stack gap={0} miw={200}>
        <Group gap="xs" wrap="nowrap">
          <Text maw={420} style={WRAP}>
            {row.name}
          </Text>
          {row.count > 1 && (
            <Text c="dimmed" size="sm">
              ×{row.count}
            </Text>
          )}
        </Group>
        {more.length > 0 && (
          <Text
            c="dimmed"
            size="sm"
            maw={420}
            style={WRAP}
            title={[...containers, ...tags, ...users].join(", ")}
          >
            {more.join(". ")}
          </Text>
        )}
      </Stack>
    </Group>
  );
}

/** The first two names, and how many there are besides. */
function firstOf(names: string[]) {
  const more = names.length - 2;
  return names.slice(0, 2).join(", ") + (more > 0 ? ` and ${more} more` : "");
}
