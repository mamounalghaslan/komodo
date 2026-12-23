import { newRunId } from "@/lib/disk";
import { requestErrorMessage, useExecute, waitForUpdate } from "@/lib/hooks";
import { notifications } from "@mantine/notifications";
import { useState } from "react";

/**
 * Scans servers, each on its own: one which is slow or offline holds up
 * no other. The result of a scan, a failure too, is in its Update.
 */
export function useDiskScan() {
  const { mutateAsync } = useExecute("ScanDisk");
  // The servers asked since the last time none was left, by id, and
  // whether they are done.
  const [asked, setAsked] = useState<Record<string, boolean>>({});

  const scan = async (servers: string[]) => {
    const run_id = newRunId();
    setAsked((asked) => ({
      ...asked,
      ...Object.fromEntries(servers.map((server) => [server, false])),
    }));
    await Promise.all(
      servers.map(async (server) => {
        // Refused, eg. as another scan runs there: notified already.
        const started = await mutateAsync({ server, run_id }).catch(
          () => undefined,
        );
        if (started) {
          await waitForUpdate(started).catch((e) =>
            notifications.show({
              message: requestErrorMessage(e),
              color: "red",
            }),
          );
        }
        setAsked((asked) => {
          const now = { ...asked, [server]: true };
          return Object.values(now).every((done) => done) ? {} : now;
        });
      }),
    );
  };

  const all = Object.values(asked);
  return {
    scan,
    /** Whether this server's scan, started here, still runs. */
    isScanning: (server: string) => asked[server] === false,
    /** How far the scans started here are, if any run. */
    progress: all.length
      ? { done: all.filter((done) => done).length, total: all.length }
      : undefined,
  };
}
