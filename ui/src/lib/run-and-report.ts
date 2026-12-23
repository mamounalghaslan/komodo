import { useUpdateDetails } from "@/components/updates/details";
import { requestErrorMessage, useExecute, waitForUpdate } from "@/lib/hooks";
import { notifications } from "@mantine/notifications";
import { Types } from "komodo_client";
import { useState } from "react";

/** The executions of the monitor which answer with one Update. */
type Runnable =
  | "TestAlerter"
  | "RotateCoreKeys"
  | "RotateAllServerKeys"
  | "BackupCoreDatabase";

type Params<T extends Runnable> = Extract<
  Types.ExecuteRequest,
  { type: T }
>["params"];

/**
 * Runs an execution and tells how it went: when it fails, its Update
 * opens, as the log says why. That it worked is notified like any
 * Update (lib/socket.tsx).
 *
 * `run` resolves once Core accepted it, and rejects when Core refused
 * (which is notified already). `running` lasts until it is done.
 */
export function useRunAndReport<T extends Runnable>(type: T) {
  const { open: openUpdate } = useUpdateDetails();
  // The compiler doesn't work out the types of a type parameter.
  const send = useExecute(type).mutateAsync as (
    params: Params<T>,
  ) => Promise<Types.Update>;
  const [running, setRunning] = useState(false);

  const report = async (started: Types.Update) => {
    try {
      const update = await waitForUpdate(started);
      if (!update.success && update._id?.$oid) openUpdate(update._id.$oid);
    } catch (e) {
      notifications.show({ message: requestErrorMessage(e), color: "red" });
    } finally {
      setRunning(false);
    }
  };

  const run = async (params: Params<T>) => {
    setRunning(true);
    try {
      report(await send(params));
    } catch (e) {
      setRunning(false);
      throw e;
    }
  };

  return { run, running };
}
