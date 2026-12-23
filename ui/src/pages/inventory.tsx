import ScansError from "@/components/scans-error";
import { fmtBytes, fmtDaysAgo } from "@/lib/disk";
import {
  readQueryOptions,
  useIsAuthenticated,
  useRead,
  useSetTitle,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { cleanupLink, imageLink, volumeLink } from "@/lib/links";
import ResourceLink from "@/resources/link";
import { Badge, Group, MultiSelect, Stack, Text } from "@mantine/core";
import { useQueries } from "@tanstack/react-query";
import { Types } from "komodo_client";
import {
  DataTable,
  filterBySplit,
  fmtDateWithMinutes,
  LabelledSwitch,
  Page,
  SearchInput,
  SortableHeader,
} from "mogh_ui";
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";

/** An image or a volume of a server. */
interface Row {
  server_id: string;
  server_name: string;
  /** With the server, unique in the table. */
  id: string;
  name: string;
  /** An image's tags besides its name. */
  tags: string[];
  to: string;
  project?: string;
  /** Undefined when it isn't known. */
  bytes?: number;
  /** When the size was measured, if that wasn't now. */
  measured_at?: number;
  /** The size comes from a scan, and the server has none. */
  not_scanned?: boolean;
  used_by: string[];
  last_used_at?: number;
}

/** The Images and the Volumes page: every one, on every server. */
export default function Inventory({ kind }: { kind: "Image" | "Volume" }) {
  const title = `${kind}s`;
  useSetTitle(title);
  const [search, setSearch] = useState("");
  const [chosen, setChosen] = useState<string[]>([]);
  const [unused, setUnused] = useState(false);

  const servers =
    useRead("ListServers", { limit: 0 }, { refetchInterval: 15_000 }).data ??
    [];
  const { rows, scansError } = useRows(kind, servers);
  const shown = useMemo(
    () =>
      filterBySplit(
        (rows ?? []).filter(
          ({ server_name, used_by }) =>
            (!chosen.length || chosen.includes(server_name)) &&
            (!unused || !used_by.length),
        ),
        search,
        ({ name, tags, project }) => [name, ...tags, project ?? ""].join(" "),
      ),
    [rows, chosen, unused, search],
  );
  const offline = servers.filter(
    ({ info, name }) =>
      info.state === Types.ServerState.NotOk &&
      (!chosen.length || chosen.includes(name)),
  );

  const Icon = ICONS[kind];
  return (
    <Page
      title={title}
      icon={Icon}
      description={`Every Docker ${kind.toLowerCase()} across all servers.`}
    >
      <Stack>
        <Group>
          <MultiSelect
            data={servers.map(({ name }) => name)}
            value={chosen}
            onChange={setChosen}
            placeholder={chosen.length ? undefined : "All servers"}
            aria-label="Servers"
            w={{ base: "100%", xs: 260 }}
          />
          <SearchInput value={search} onSearch={setSearch} />
          <LabelledSwitch
            label="Only unused"
            checked={unused}
            onCheckedChange={setUnused}
          />
        </Group>
        {offline.length > 0 && (
          <Text c="dimmed" size="sm">
            Offline, so not listed: {offline.map(({ name }) => name).join(", ")}
          </Text>
        )}
        <ScansError error={scansError} />
        <DataTable
          tableKey={`${title.toLowerCase()}-page`}
          data={shown}
          loading={!rows}
          getRowId={({ server_id, id }) => `${server_id} ${id}`}
          columns={[
            {
              accessorKey: "name",
              header: ({ column }) => (
                <SortableHeader column={column} title="Name" />
              ),
              cell: ({ row: { original: row } }) => (
                <Group gap="xs" wrap="nowrap">
                  <Icon size="1rem" color="var(--mantine-color-dimmed)" />
                  <Text
                    className="hover-underline text-ellipsis"
                    maw={480}
                    title={[row.name, ...row.tags].join(", ")}
                    renderRoot={(props) => <Link to={row.to} {...props} />}
                  >
                    {row.name}
                  </Text>
                  {row.tags.length > 0 && (
                    <Text c="dimmed" size="sm">
                      +{row.tags.length} tag{row.tags.length === 1 ? "" : "s"}
                    </Text>
                  )}
                </Group>
              ),
            },
            {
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
                  <Text>{row.original.project}</Text>
                ) : (
                  <Text c="dimmed">None</Text>
                ),
            },
            {
              accessorKey: "bytes",
              header: ({ column }) => (
                <SortableHeader
                  column={column}
                  title="Size"
                  sortDescFirst
                  description={
                    kind === "Volume"
                      ? "From the last cleanup scan, as measuring volumes is slow. It only measures those which no container has."
                      : "With the layers it shares with other images. Deleting it can free less, see Cleanup."
                  }
                />
              ),
              cell: ({ row }) => <SizeCell row={row.original} />,
            },
            {
              id: "used",
              header: "Used by",
              cell: ({ row }) => <UsedBy row={row.original} />,
            },
          ]}
        />
      </Stack>
    </Page>
  );
}

/** What a scan calls them. */
const SCANNED_KINDS = {
  Image: [Types.DiskItemKind.Image],
  Volume: [Types.DiskItemKind.Volume, Types.DiskItemKind.CiCache],
};

/**
 * The rows, undefined while they load, and why what the last scans found
 * is missing in them, if it is.
 */
function useRows(
  kind: "Image" | "Volume",
  servers: Types.ServerListItem[],
): { rows: Row[] | undefined; scansError: unknown } {
  const authenticated = useIsAuthenticated();
  const options = { refetchInterval: 15_000 };
  const images = useRead(
    "ListAllImages",
    {},
    { ...options, enabled: kind === "Image" },
  ).data;
  const volumes = useRead(
    "ListAllVolumes",
    {},
    { ...options, enabled: kind === "Volume" },
  ).data;
  const {
    data: scans,
    isPending: scansLoading,
    error,
  } = useRead("ListLatestDiskScans", {});
  // Neither list has the compose projects, but the containers do.
  const projects = useQueries({
    queries: servers.map(({ id }) =>
      readQueryOptions(
        "ListContainers",
        { server: id },
        authenticated,
        options,
      ),
    ),
    combine: (results) =>
      Object.fromEntries(
        results.flatMap(({ data }, i) =>
          (data ?? []).map(({ name, compose_project }) => [
            `${servers[i].id} ${name}`,
            compose_project,
          ]),
        ),
      ),
  });

  const rows = useMemo(() => {
    const listed = kind === "Image" ? images : volumes;
    // The size of a volume is in the scans, that of an image isn't.
    if (!listed || (kind === "Volume" && scansLoading)) return undefined;
    // What the last scans found unused.
    const found = new Map(
      (scans ?? []).flatMap(({ server_id, started_at, items = [] }) =>
        items
          .filter((item) => SCANNED_KINDS[kind].includes(item.kind))
          .map((item) => [`${server_id} ${item.id}`, { ...item, started_at }]),
      ),
    );
    const scannedServers =
      scans && new Set(scans.map(({ server_id }) => server_id));
    return listed.map((item): Row => {
      const { server_id, server_name, name, used_by } = item;
      const id = "id" in item ? item.id : name;
      const scanned = found.get(`${server_id} ${id}`);
      const project =
        used_by
          .map((container) => projects[`${server_id} ${container}`])
          .find((project) => project) || scanned?.project;
      const row = { server_id, server_name, id, name, used_by, project };
      if ("id" in item) {
        return {
          ...row,
          tags: item.tags.filter((tag) => tag !== name),
          to: imageLink(server_id, name),
          bytes: item.size,
          last_used_at: scanned?.last_used_at || undefined,
        };
      }
      // Not one created again since, under the same name.
      const measured =
        scanned?.created_at &&
        item.created &&
        Date.parse(item.created) === scanned.created_at
          ? scanned
          : undefined;
      return {
        ...row,
        tags: [],
        to: volumeLink(server_id, name),
        bytes: measured?.bytes,
        measured_at: measured?.started_at,
        not_scanned: scannedServers && !scannedServers.has(server_id),
      };
    });
  }, [kind, images, volumes, scans, scansLoading, projects]);
  return { rows, scansError: scans ? undefined : error };
}

function SizeCell({ row: { bytes, measured_at, not_scanned } }: { row: Row }) {
  if (bytes === undefined) {
    return <Text c="dimmed">{not_scanned ? "Not scanned" : "Unknown"}</Text>;
  }
  return (
    <Group gap="xs" wrap="nowrap">
      <Text>{fmtBytes(bytes)}</Text>
      {measured_at && (
        <Text c="dimmed" size="sm">
          as of {fmtDateWithMinutes(new Date(measured_at))}
        </Text>
      )}
    </Group>
  );
}

function UsedBy({ row }: { row: Row }) {
  if (row.used_by.length) {
    const names = row.used_by.join(", ");
    return (
      <Text className="text-ellipsis" maw={420} title={names}>
        {names}
      </Text>
    );
  }
  return (
    <Group gap="xs" wrap="nowrap">
      <Badge color="red" variant="light" tt="none">
        Unused
      </Badge>
      {row.last_used_at !== undefined && (
        <Text c="dimmed" size="sm">
          {fmtDaysAgo(row.last_used_at)}
        </Text>
      )}
      <Text
        size="sm"
        className="hover-underline"
        renderRoot={(props) => (
          <Link to={cleanupLink(row.server_name)} {...props} />
        )}
      >
        Clean up
      </Text>
    </Group>
  );
}
