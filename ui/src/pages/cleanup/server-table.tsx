import { diskUse, fmtBytes } from "@/lib/disk";
import { useDiskScan } from "@/lib/disk-scan";
import { readQueryOptions, useIsAuthenticated, useRead } from "@/lib/hooks";
import { useServerThresholds } from "@/resources/server/hooks";
import { ServerNameCell } from "@/resources/server/table/stats";
import { Button, Group, Loader, Table, Text } from "@mantine/core";
import { useQueries } from "@tanstack/react-query";
import { Types } from "komodo_client";
import { fmtDateWithMinutes, hexColorByIntention } from "mogh_ui";
import { KeyboardEvent, ReactNode } from "react";

/** A server, what its last scan found, and what runs on it now. */
export interface CleanupServer {
  server: Types.ServerListItem;
  enabled: boolean;
  /** Its last good scan. */
  scan?: Types.DiskScan;
  /** Whether it has one isn't known: the scans couldn't be loaded. */
  scanUnknown: boolean;
  busy?: "Scanning" | "Cleaning up";
  /** Its last scan, if that failed. */
  failed?: Types.FailedDiskScan;
}

/**
 * All servers, those with the most to free first, undefined while they
 * load. Without their scans if those can't be loaded, and why.
 */
export function useCleanupServers(): {
  servers: CleanupServer[] | undefined;
  scansError: unknown;
} {
  const authenticated = useIsAuthenticated();
  const servers = useRead(
    "ListServers",
    { limit: 0 },
    { refetchInterval: 15_000 },
  ).data;
  const latest = useRead("ListLatestDiskScans", {});
  const scans = latest.data;
  // These also have the scans which failed.
  const summaries = useRead("ListDiskScanSummaries", {});
  // What runs on a server, whoever started it. Each Update of a server
  // reads it again.
  const states = useQueries({
    queries: (servers ?? []).map(({ id }) =>
      readQueryOptions("GetServerActionState", { server: id }, authenticated, {
        refetchInterval: 10_000,
      }),
    ),
  });
  const scansError =
    (scans ? undefined : latest.error) ??
    (summaries.data ? undefined : summaries.error);
  if (!servers || latest.isPending || summaries.isPending) {
    return { servers: undefined, scansError };
  }
  const rows = servers
    .map((server, i) => ({
      server,
      enabled: server.info.state !== Types.ServerState.Disabled,
      scan: scans?.find(({ server_id }) => server_id === server.id),
      scanUnknown: !scans,
      busy: states[i]?.data?.scanning_disk
        ? ("Scanning" as const)
        : states[i]?.data?.cleaning_disk
          ? ("Cleaning up" as const)
          : undefined,
      failed:
        summaries.data?.find(({ server_id }) => server_id === server.id)
          ?.failed ?? undefined,
    }))
    .sort((a, b) => freeable(b) - freeable(a));
  return { servers: rows, scansError };
}

/** Those never scanned come last. */
const freeable = ({ scan }: CleanupServer) =>
  scan ? (scan.totals?.bytes ?? 0) : -1;

const cache = ({ build_cache, ci_cache }: Types.DiskTotals) =>
  build_cache.bytes + ci_cache.bytes;

export default function ServerTable({
  servers,
  chosen,
  choose,
  scan,
  diskScan,
}: {
  /** Undefined while they load. */
  servers: CleanupServer[] | undefined;
  /** The name of the chosen server. */
  chosen: string | undefined;
  choose: (server: string | undefined) => void;
  scan: (server: CleanupServer) => void;
  diskScan: ReturnType<typeof useDiskScan>;
}) {
  const points = useRead("ListDiskScanHistory", {}).data ?? [];
  const sum = (value: (totals: Types.DiskTotals) => number) =>
    (servers ?? []).reduce(
      (sum, { scan }) => sum + (scan?.totals ? value(scan.totals) : 0),
      0,
    );
  return (
    <Table.ScrollContainer
      minWidth={900}
      className="bordered-light"
      bdrs="md"
      px="lg"
      pb="sm"
    >
      <Table highlightOnHover borderColor="accent-border">
        <Table.Thead>
          <Table.Tr>
            <Table.Th>Server</Table.Th>
            <Table.Th>Stopped containers</Table.Th>
            <Table.Th>Unused images</Table.Th>
            <Table.Th>Unattached volumes</Table.Th>
            <Table.Th>Build and CI cache</Table.Th>
            <Table.Th>Can be freed</Table.Th>
            <Table.Th>Docker disk</Table.Th>
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {!servers && (
            <Table.Tr>
              <Table.Td colSpan={7}>
                <Loader size="sm" />
              </Table.Td>
            </Table.Tr>
          )}
          {servers?.map((row) => (
            <ServerRow
              key={row.server.id}
              row={row}
              busy={diskScan.isScanning(row.server.id) ? "Scanning" : row.busy}
              use={row.scan && diskUse(row.scan, points)}
              chosen={chosen === row.server.name}
              toggle={() =>
                choose(chosen === row.server.name ? undefined : row.server.name)
              }
              scan={() => scan(row)}
            />
          ))}
        </Table.Tbody>
        {servers && !servers.some(({ scanUnknown }) => scanUnknown) && (
          <Table.Tfoot>
            <Table.Tr>
              <Table.Th>Total</Table.Th>
              {servers.some(({ scan }) => scan) ? (
                <>
                  <Table.Th>
                    {sum((totals) => totals.containers.count)}
                  </Table.Th>
                  <Table.Th>
                    {fmtBytes(sum((totals) => totals.images.bytes))}
                  </Table.Th>
                  <Table.Th>
                    {fmtBytes(sum((totals) => totals.volumes.bytes))}
                  </Table.Th>
                  <Table.Th>{fmtBytes(sum(cache))}</Table.Th>
                  <Table.Th>
                    {fmtBytes(sum((totals) => totals.bytes))}
                  </Table.Th>
                  <Table.Th />
                </>
              ) : (
                <Table.Th colSpan={6}>
                  <Text c="dimmed">Not scanned</Text>
                </Table.Th>
              )}
            </Table.Tr>
          </Table.Tfoot>
        )}
      </Table>
    </Table.ScrollContainer>
  );
}

function ServerRow({
  row: { server, enabled, scan: lastScan, scanUnknown, failed },
  busy,
  use,
  chosen,
  toggle,
  scan,
}: {
  row: CleanupServer;
  busy: CleanupServer["busy"];
  use: ReturnType<typeof diskUse>;
  chosen: boolean;
  toggle: () => void;
  scan: () => void;
}) {
  const { diskWarning } = useServerThresholds(server.id);
  const totals = lastScan?.totals;
  const notes: ReactNode[] = [
    ...(failed && !busy
      ? [<ScanError failed={failed} since={lastScan?.started_at} />]
      : []),
    // What the agent left out: without it "nothing found" misleads.
    ...(lastScan?.notes ?? []),
  ];
  const last = notes.length - 1;
  const props = (note?: number) => ({
    style: {
      cursor: "pointer",
      // One row with its notes.
      ...((note ?? -1) < last ? { borderBottom: "none" } : {}),
    },
    bg: chosen ? "var(--mantine-color-accent-3)" : undefined,
    onClick: toggle,
    // One stop for the keyboard: the row, not its notes.
    ...(note === undefined && {
      tabIndex: 0,
      "aria-selected": chosen,
      onKeyDown: (e: KeyboardEvent) => {
        if (e.key === "Enter" && e.target === e.currentTarget) toggle();
      },
    }),
  });
  return (
    <>
      <Table.Tr {...props()}>
        <Table.Td>
          <Group gap="xs" wrap="nowrap">
            <ServerNameCell server={server} />
            {busy && (
              <>
                <Loader size="0.9rem" />
                <Text c="dimmed" size="sm">
                  {busy}
                </Text>
              </>
            )}
          </Group>
        </Table.Td>
        {totals ? (
          <>
            <Table.Td>
              <Dimmed zero={!totals.containers.count}>
                {totals.containers.count}
              </Dimmed>
            </Table.Td>
            <SizeCell bytes={totals.images.bytes} />
            <SizeCell bytes={totals.volumes.bytes} />
            <SizeCell bytes={cache(totals)} />
            <Table.Td>
              <Text fw={700}>{fmtBytes(totals.bytes)}</Text>
            </Table.Td>
            <Table.Td>
              {use && (
                <Group gap={6} wrap="nowrap">
                  <Text
                    c={
                      use.now >= diskWarning
                        ? hexColorByIntention("Warning")
                        : undefined
                    }
                  >
                    {use.now.toFixed(0)}% full
                  </Text>
                  {totals.bytes > 0 && (
                    <Text c="dimmed">→ {use.after.toFixed(0)}% after</Text>
                  )}
                </Group>
              )}
            </Table.Td>
          </>
        ) : (
          <Table.Td colSpan={6}>
            <Group gap="sm">
              <Text c="dimmed">{scanUnknown ? "Unknown" : "Not scanned"}</Text>
              {enabled && !busy && (
                <Button
                  size="compact-sm"
                  onClick={(e) => {
                    e.stopPropagation();
                    scan();
                  }}
                >
                  Scan now
                </Button>
              )}
            </Group>
          </Table.Td>
        )}
      </Table.Tr>
      {notes.map((note, i) => (
        <Table.Tr key={i} {...props(i)}>
          <Table.Td colSpan={7} pt={0}>
            <Text size="sm">{note}</Text>
          </Table.Td>
        </Table.Tr>
      ))}
    </>
  );
}

function SizeCell({ bytes }: { bytes: number }) {
  return (
    <Table.Td>
      <Dimmed zero={!bytes}>{fmtBytes(bytes)}</Dimmed>
    </Table.Td>
  );
}

function Dimmed({ zero, children }: { zero: boolean; children: ReactNode }) {
  return <Text c={zero ? "dimmed" : undefined}>{children}</Text>;
}

/** Why the last scan of a server failed. */
function ScanError({
  failed: { started_at, error },
  since,
}: {
  failed: Types.FailedDiskScan;
  /** When the scan the numbers are from was made, if there is one. */
  since: number | undefined;
}) {
  return (
    <>
      <Text span inherit c="red" role="alert">
        Scan failed {fmtDateWithMinutes(new Date(started_at))}: {error}
      </Text>
      {!!since && (
        <Text span inherit c="dimmed">
          {" "}
          The numbers are from {fmtDateWithMinutes(new Date(since))}.
        </Text>
      )}
    </>
  );
}
