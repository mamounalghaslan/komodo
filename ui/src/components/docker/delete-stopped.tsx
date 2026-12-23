import DiskCleanup from "@/components/disk-cleanup";
import { missingNote, planContainers, ScanResult } from "@/lib/disk";
import { useDiskScan } from "@/lib/disk-scan";
import { requestErrorMessage, useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Button, Stack, Text } from "@mantine/core";
import { useState } from "react";

/** A stopped container of a table. */
export interface StoppedContainer {
  server_id: string;
  id?: string;
  name: string;
}

/**
 * Deletes the `selected` containers, like the Cleanup page does: only
 * what the last scan of their server found.
 */
export default function DeleteStopped({
  selected,
  onStarted,
}: {
  selected: StoppedContainer[];
  /** Called when a server began to delete. */
  onStarted: () => void;
}) {
  const { data: scans, refetch } = useRead("ListLatestDiskScans", {});
  const servers = useRead("ListServers", { limit: 0 }).data;
  const { scan } = useDiskScan({ inlineError: true });
  // As it was at the click: the table goes on changing below.
  const [open, setOpen] = useState<{
    containers: StoppedContainer[];
    scanning: boolean;
    /** Counts the scans, for a new dialog with what the last found. */
    scans: number;
    /** How the last scan of each server scanned here ended, by id. */
    results: Record<string, ScanResult>;
    plan: ReturnType<typeof planContainers<StoppedContainer>>;
  }>();

  const missing = open?.plan.missing ?? [];
  // Why, for each server they are on.
  const notes = [...new Set(missing.map((c) => c.server_id))].map((id) => {
    const name = servers?.find((server) => server.id === id)?.name ?? id;
    const containers = missing.filter((c) => c.server_id === id);
    return {
      id,
      name,
      ...missingNote(
        name,
        containers.map(({ name }) => name),
        open?.results[id],
      ),
    };
  });
  const toScan = notes.filter(({ canScan }) => canScan);

  const rescan = async () => {
    const containers = open?.containers;
    setOpen((open) => open && { ...open, scanning: true });
    const results = await scan(toScan.map(({ id }) => id));
    const { data = [], error } = await refetch();
    // Without what they found, the scans tell nothing.
    if (error) {
      for (const id in results) {
        results[id] = { error: requestErrorMessage(error) };
      }
    }
    // Unless it was closed meanwhile, and maybe opened for others.
    setOpen((open) =>
      open?.containers === containers
        ? open && {
            ...open,
            scanning: false,
            scans: open.scans + 1,
            results: { ...open.results, ...results },
            plan: planContainers(open.containers, data),
          }
        : open,
    );
  };

  return (
    <>
      <Button
        variant="filled"
        color="red"
        leftSection={<ICONS.Delete size="1rem" />}
        disabled={!selected.length || !scans}
        onClick={() =>
          setOpen({
            // A copy, which tells this dialog from the next.
            containers: [...selected],
            scanning: false,
            scans: 0,
            results: {},
            plan: planContainers(selected, scans ?? []),
          })
        }
      >
        {selected.length ? `Delete ${selected.length} stopped` : "Delete stopped"}
      </Button>
      {open && (
        <DiskCleanup
          key={open.scans}
          plan={open.scanning ? [] : open.plan.plan}
          close={() => setOpen(undefined)}
          onStarted={onStarted}
          emptyTitle={
            open.scanning
              ? "Scanning"
              : toScan.length
                ? "Scan first"
                : undefined
          }
          note={
            notes.length > 0 && (
              <Stack gap="xs" align="start">
                {notes.map(({ id, text, error }) => (
                  <div key={id}>
                    <Text style={{ overflowWrap: "anywhere" }}>{text}</Text>
                    {error && !open.scanning && (
                      <Text
                        c="red"
                        role="alert"
                        style={{ overflowWrap: "anywhere" }}
                      >
                        {error}
                      </Text>
                    )}
                  </div>
                ))}
                {toScan.length > 0 && (
                  <Button
                    size="xs"
                    leftSection={<ICONS.Refresh size="1rem" />}
                    loading={open.scanning}
                    onClick={rescan}
                  >
                    Scan {toScan.map(({ name }) => name).join(", ")}
                  </Button>
                )}
              </Stack>
            )
          }
        />
      )}
    </>
  );
}
