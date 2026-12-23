import { newRunId, scanError, ScanResult } from "@/lib/disk";
import { requestErrorMessage, useExecute, waitForUpdate } from "@/lib/hooks";
import { notifications } from "@mantine/notifications";
import { useState } from "react";

/**
 * Scans servers, each on its own: one which is slow or offline holds up
 * no other. With `inlineError` the caller shows the errors: a refused
 * scan then gives no notification.
 */
export function useDiskScan({ inlineError }: { inlineError?: boolean } = {}) {
  const { mutateAsync } = useExecute("ScanDisk", { inlineError });
  // The servers asked since the last time none was left, by id, and
  // whether they are done.
  const [asked, setAsked] = useState<Record<string, boolean>>({});

  const scanOne = async (
    server: string,
    run_id: string,
  ): Promise<ScanResult> => {
    let started;
    try {
      started = await mutateAsync({ server, run_id });
    } catch (e) {
      // Refused, eg. as another scan runs there.
      return { error: requestErrorMessage(e) };
    }
    try {
      return { error: scanError(await waitForUpdate(started)) };
    } catch (e) {
      const error = requestErrorMessage(e);
      if (!inlineError) notifications.show({ message: error, color: "red" });
      return { error };
    }
  };

  /** How the scan of each server ended, by id. */
  const scan = async (
    servers: string[],
  ): Promise<Record<string, ScanResult>> => {
    const run_id = newRunId();
    setAsked((asked) => ({
      ...asked,
      ...Object.fromEntries(servers.map((server) => [server, false])),
    }));
    const results = await Promise.all(
      servers.map(async (server) => {
        const result = await scanOne(server, run_id);
        setAsked((asked) => {
          const now = { ...asked, [server]: true };
          return Object.values(now).every((done) => done) ? {} : now;
        });
        return [server, result] as const;
      }),
    );
    return Object.fromEntries(results);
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
