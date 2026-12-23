import DiskCleanup from "@/components/disk-cleanup";
import { planContainers } from "@/lib/disk";
import { useDiskScan } from "@/lib/disk-scan";
import { useRead } from "@/lib/hooks";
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
  const { scan } = useDiskScan();
  // As it was at the click: the table goes on changing below.
  const [open, setOpen] = useState<{
    containers: StoppedContainer[];
    scanning: boolean;
    /** Counts the scans, for a new dialog with what the last found. */
    scanned: number;
    plan: ReturnType<typeof planContainers<StoppedContainer>>;
  }>();

  const missing = open?.plan.missing ?? [];
  const missingServers = [...new Set(missing.map((c) => c.server_id))];
  const names = missingServers.map(
    (id) => servers?.find((server) => server.id === id)?.name ?? id,
  );

  const rescan = async () => {
    setOpen((open) => open && { ...open, scanning: true });
    await scan(missingServers);
    const { data = [] } = await refetch();
    // Unless it was closed meanwhile.
    setOpen(
      (open) =>
        open && {
          ...open,
          scanning: false,
          scanned: open.scanned + 1,
          plan: planContainers(open.containers, data),
        },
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
            containers: selected,
            scanning: false,
            scanned: 0,
            plan: planContainers(selected, scans ?? []),
          })
        }
      >
        {selected.length ? `Delete ${selected.length} stopped` : "Delete stopped"}
      </Button>
      {open && (
        <DiskCleanup
          key={open.scanned}
          plan={open.scanning ? [] : open.plan.plan}
          close={() => setOpen(undefined)}
          onStarted={onStarted}
          note={
            missing.length > 0 && (
              <Stack gap="xs" align="start">
                <Text>
                  {open.scanned
                    ? "The scan didn't find these, so they can't be deleted: "
                    : `Not in the last scan of ${names.join(", ")}, so they can't be deleted yet: `}
                  {missing.map(({ name }) => name).join(", ")}
                </Text>
                {!open.scanned && (
                  <Button
                    size="xs"
                    leftSection={<ICONS.Refresh size="1rem" />}
                    loading={open.scanning}
                    onClick={rescan}
                  >
                    Scan {names.join(", ")}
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
