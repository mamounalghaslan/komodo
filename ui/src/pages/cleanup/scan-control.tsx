import { useDiskScan } from "@/lib/disk-scan";
import { ICONS } from "@/lib/icons";
import { Button, Group, Loader, Stack, Text } from "@mantine/core";
import { fmtDateWithMinutes } from "mogh_ui";
import { CleanupServer } from "./server-table";

/** Scans the `servers`: all, or the chosen one. */
export default function ScanControl({
  servers = [],
  loading,
  diskScan: { scan, isScanning, progress },
}: {
  servers: CleanupServer[] | undefined;
  /** What the servers are isn't known yet. */
  loading: boolean;
  diskScan: ReturnType<typeof useDiskScan>;
}) {
  const running = servers.filter(
    ({ server, busy }) => busy === "Scanning" || isScanning(server.id),
  );
  const idle = servers.filter(
    (row) => row.enabled && !row.busy && !isScanning(row.server.id),
  );
  const last = Math.max(0, ...servers.map(({ scan }) => scan?.started_at ?? 0));
  const count = running.length;
  return (
    <Group>
      <Stack gap={0} align="end">
        <Text size="sm">
          {!count
            ? last
              ? `Last scan ${fmtDateWithMinutes(new Date(last))}`
              : loading
                ? "Loading"
                : servers.some(({ scanUnknown }) => scanUnknown)
                  ? "Last scan unknown"
                  : "Not scanned"
            : progress
              ? `Scanning, ${progress.done} of ${progress.total} server${progress.total === 1 ? "" : "s"} done`
              : // Started elsewhere, or before the page was loaded.
                `Scanning ${count === 1 ? running[0].server.name : `${count} servers`}`}
        </Text>
        <Text size="sm" c="dimmed">
          Only runs when you click
        </Text>
      </Stack>
      <Button
        onClick={() => scan(idle.map(({ server }) => server.id))}
        disabled={count > 0 || !idle.length}
        leftSection={
          count ? <Loader size="1rem" /> : <ICONS.Refresh size="1rem" />
        }
      >
        Scan now
      </Button>
    </Group>
  );
}
