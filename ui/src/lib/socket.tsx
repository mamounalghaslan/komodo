import { atom, useAtom } from "jotai";
import { ReactNode, useCallback, useEffect, useMemo, useRef } from "react";
import { QueryKey, useQueryClient } from "@tanstack/react-query";
import { Types } from "komodo_client";
import {
  useInvalidate,
  useIsAuthenticated,
  komodo_client,
  useRead,
  useUser,
  useUserRecheck,
} from "@/lib/hooks";
import {
  coalescedInvalidator,
  updateListItemChanged,
} from "@/lib/socket-batching";
import { rememberDeletedId } from "@/lib/deleted-resources";
import { ResourceComponents, UsableResource } from "@/resources";
import { notifications } from "@mantine/notifications";
import { Badge, Group, Text } from "@mantine/core";
import ResourceName from "@/resources/name";
import { fmtUpperCamelcase } from "mogh_ui";

const wsAtom = atom<{
  ws: WebSocket | undefined;
  connected: boolean;
  count: number;
}>({
  ws: undefined,
  connected: false,
  count: 0,
});

/**
 * A gap longer than Core's keep-alive interval (`WS_KEEP_ALIVE_INTERVAL`,
 * 30s) means the socket could have died without us seeing the close, so
 * anything it would have delivered has to be assumed missed.
 */
const STALE_AFTER_MS = 30_000;

/** How often to check for a wall clock jump (ie. the machine was suspended). */
const SLEEP_WATCHDOG_INTERVAL_MS = 10_000;

export function useWebsocketConnected() {
  return useAtom(wsAtom)[0].connected;
}

export function useWebsocketReconnect() {
  const [ws, set] = useAtom(wsAtom);

  return () => {
    // Close any socket which is not already closing / closed,
    // including one still CONNECTING, so it cannot leak a second
    // logged in socket which duplicates every update.
    if (ws.ws && ws.ws.readyState < WebSocket.CLOSING) {
      ws.ws.close();
    }
    set((ws) => ({
      ws: undefined,
      connected: false,
      count: ws.count + 1,
    }));
  };
}

export const WebsocketProvider = ({ children }: { children: ReactNode }) => {
  // Only connect while the token is good: Core refuses the socket's
  // login otherwise, and each refusal (one per reconnect, every 5s)
  // counts against its per IP auth rate limit, which logging in shares.
  // The user Core loaded stays cached after it refuses the token
  // (`useIsAuthenticated`).
  const authenticated = useIsAuthenticated();
  const { data: cachedUser, failureCount } = useUser();
  const user = authenticated ? cachedUser : undefined;
  // While `GetUser` is retrying (Core not answering, or failing to
  // authenticate, eg. its database unreachable), no new socket is
  // opened: its login would fail and count against the auth rate
  // limit too. The socket in place is kept, and one is opened again
  // once Core answers.
  const userFailing = failureCount > 0;
  const qc = useQueryClient();
  // Messages invalidate through one batcher per query client: a burst
  // refetches each query once right away and once at its end.
  const invalidate = useMemo(() => coalescedInvalidator(qc), [qc]);
  const userRecheck = useUserRecheck();
  const [ws, setWs] = useAtom(wsAtom);
  const countRef = useRef<number>(ws.count);
  const reconnect = useWebsocketReconnect();
  const disable_reconnect = useRead("GetCoreInfo", {}, { enabled: !!user }).data
    ?.disable_websocket_reconnect;

  // The resume listeners below outlive a render, so they have to reach
  // the current reconnect rather than the one they were registered with
  // (which closes over a since replaced socket).
  const reconnectRef = useRef(reconnect);
  reconnectRef.current = reconnect;
  const wsRef = useRef(ws.ws);
  wsRef.current = ws.ws;

  useEffect(() => {
    countRef.current = ws.count;
  }, [ws.count]);

  const on_update_fn = useCallback(
    (update: Types.UpdateListItem) => onUpdate(update, invalidate),
    [invalidate],
  );

  useEffect(() => {
    if (!user && ws.ws) {
      // Logged out, tear down the socket so a logged out
      // tab does not keep receiving the previous user's updates.
      if (ws.ws.readyState < WebSocket.CLOSING) {
        ws.ws.close();
      }
      setWs((ws) => ({ ...ws, ws: undefined, connected: false }));
      return;
    }
    if (
      user &&
      !userFailing &&
      !disable_reconnect &&
      ws.ws?.readyState === WebSocket.CLOSED
    ) {
      // The socket closed, and its reconnect below was cancelled by
      // this effect running again (eg. `GetUser` started failing
      // meanwhile, and no socket was opened until it answered).
      reconnect();
      return;
    }
    if (
      user &&
      !userFailing &&
      disable_reconnect !== undefined &&
      ws.ws === undefined
    ) {
      // make a copy of the count to not change.
      const count = ws.count;
      let timeout = -1;
      const socket = komodo_client().get_update_websocket({
        on_login: () => {
          console.info(count, "| Logged into Update websocket");
          setWs((ws) => ({ ...ws, connected: true }));
          if (count > 0) {
            // Not the first socket of this page load, so there was a window
            // with no socket - and a gap in the socket is a gap in
            // invalidations. Resync everything on screen.
            console.info(count, "| Resyncing queries after reconnect");
            qc.invalidateQueries();
          }
        },
        on_update: on_update_fn,
        on_invalid_user: (msg) => {
          console.warn(count, "| Update websocket user invalid", msg);
          // Requery the user so the UI can show the login page. Also for
          // a login which failed otherwise (eg. `[500 ...]`), which
          // `GetUser` then retries: without restarting a retry in
          // progress, which would lose its backoff.
          userRecheck();
        },
        on_close: () => {
          console.info(count, "| Update websocket connection closed");
          setWs((ws) => ({ ...ws, connected: false }));
          if (!disable_reconnect) {
            timeout = window.setTimeout(() => {
              if (countRef.current === count) {
                console.info(count, "| Automatically triggering reconnect");
                reconnect();
              }
            }, 5_000);
          }
        },
      });
      setWs((ws) => ({ ...ws, ws: socket }));
      return () => clearTimeout(timeout);
    }
    // The socket keeps the callbacks it was created with, which only reach
    // stable values (the query client, the atom setter).
    // eslint-disable-next-line react-hooks/exhaustive-deps -- reconnect / userRecheck / on_update_fn are recreated every render, rerunning on each would clear the pending reconnect timeout and reconnect right away (a reconnect loop while Core is down)
  }, [user, userFailing, disable_reconnect, ws.ws, ws.count]);

  /**
   * A socket which survived a browser sleep can sit in
   * readyState OPEN with nothing flowing. Core's keep-alive pings are
   * protocol level, so the browser answers them without ever telling JS,
   * and `connected` only flips false on close.
   *
   * So after any long pause, rebuild the socket if it cannot be trusted.
   * `on_login` resyncs once it is back, and otherwise resync here, since
   * whatever was missed during the gap never triggered resync.
   *
   * `force` is for the pauses which actually produce half open sockets
   * (suspend, network loss). A backgrounded tab should keep its socket,
   * so there readyState is enough to go on.
   */
  const lastResumeRef = useRef(0);
  const onResume = useCallback(
    (pausedFor: number, force: boolean) => {
      if (pausedFor < STALE_AFTER_MS) return;
      // One resume can trip several of the triggers below (waking a
      // suspended machine fires `online` and jumps the wall clock).
      const now = Date.now();
      if (now - lastResumeRef.current < SLEEP_WATCHDOG_INTERVAL_MS) return;
      lastResumeRef.current = now;
      console.info("Resuming after", Math.round(pausedFor / 1000), "s pause");
      const untrusted =
        force || !wsRef.current || wsRef.current.readyState !== WebSocket.OPEN;
      if (user && !disable_reconnect && untrusted) {
        // Rebuilding the socket resyncs on login, so don't also do it here.
        reconnectRef.current();
      } else {
        // Reconnect disabled server side, or the socket looks fine - either
        // way a refetch is what keeps the page current across the gap.
        qc.invalidateQueries();
      }
    },
    [qc, user, disable_reconnect],
  );

  // Tab visibility. A tab opened in the background seeds `hiddenAt` at mount
  // so the first foreground measures real elapsed time rather than forever.
  const hiddenAtRef = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (
      hiddenAtRef.current === undefined &&
      document.visibilityState === "hidden"
    ) {
      hiddenAtRef.current = Date.now();
    }
    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") {
        hiddenAtRef.current = Date.now();
        return;
      }
      const hiddenAt = hiddenAtRef.current;
      hiddenAtRef.current = undefined;
      onResume(hiddenAt ? Date.now() - hiddenAt : Infinity, false);
    };
    // Regaining the network drops updates for however long it was gone,
    // and leaves the old socket half open.
    const onOnline = () => onResume(Infinity, true);
    document.addEventListener("visibilitychange", onVisibilityChange);
    window.addEventListener("online", onOnline);
    return () => {
      document.removeEventListener("visibilitychange", onVisibilityChange);
      window.removeEventListener("online", onOnline);
    };
  }, [onResume]);

  // Wall clock watchdog: timers do not run while the machine is suspended,
  // so a tick arriving far later than scheduled means the page was asleep.
  // Covers sleeping with the tab visible, where no visibilitychange fires.
  useEffect(() => {
    let last = Date.now();
    const interval = setInterval(() => {
      const now = Date.now();
      const drift = now - last;
      last = now;
      // While hidden, browsers throttle timers hard enough to look like
      // sleep. Leave that case to the visibilitychange handler.
      if (document.visibilityState !== "visible") return;
      onResume(drift, true);
    }, SLEEP_WATCHDOG_INTERVAL_MS);
    return () => clearInterval(interval);
  }, [onResume]);

  return <>{children}</>;
};

type Invalidate = ReturnType<typeof useInvalidate>;

// Prevents multiple redundant in progress notifications
const IN_PROGRESS_UPDATES: Set<string> = new Set();

// What the lists last showed of the Updates in progress.
const LISTED_UPDATES = new Map<string, string>();

function onUpdate(
  update: Types.UpdateListItem,
  invalidateKeys: (...keys: QueryKey[]) => void,
) {
  // The reads, type checked.
  const invalidate: Invalidate = invalidateKeys;
  if (!update?.target) return;
  // Before the reads below: none is sent for a deleted server.
  if (
    update.operation === Types.Operation.DeleteServer &&
    update.status === Types.UpdateStatus.Complete &&
    update.success
  ) {
    rememberDeletedId(update.target.id);
  }
  const RC = ResourceComponents[update.target.type as UsableResource];
  const [state, color] =
    update.status !== Types.UpdateStatus.Complete
      ? (["In Progress", "blue"] as const)
      : update.success
        ? (["Complete", "green"] as const)
        : (["Failed", "red"] as const);

  function notify(id?: string) {
    notifications.show({
      id,
      title: (
        <Group gap="sm">
          <Text>{fmtUpperCamelcase(update.operation)}</Text>
          <Badge color={color}>{state}</Badge>
        </Group>
      ),
      message: RC ? (
        <ResourceName
          type={update.target.type as UsableResource}
          id={update.target.id}
        />
      ) : (
        <Text>System</Text>
      ),
      color,
    });
  }

  if (update.operation === Types.Operation.ScanDisk && state !== "Failed") {
    // One click scans every server, and the Cleanup page shows how far
    // it is: two notifications per server would hide all others.
  } else if (state === "In Progress") {
    if (!IN_PROGRESS_UPDATES.has(update.id)) {
      IN_PROGRESS_UPDATES.add(update.id);
      notify(update.id);
    }
  } else {
    IN_PROGRESS_UPDATES.delete(update.id);
    // The one which says "In Progress".
    notifications.hide(update.id);
    notify();
  }

  // The open Update (its logs) and the server's busy state
  invalidate(["GetUpdate", { id: update.id }]);
  if (update.target.type === "Server") {
    invalidate(["GetServerActionState", { server: update.target.id }]);
  }

  // The lists show an Update's status, which changes when it starts,
  // fails or completes, not with each log message in between.
  if (updateListItemChanged(LISTED_UPDATES, update)) {
    invalidate(["ListUpdates"]);
  }

  // Do invalidations of these only if update is completed
  if (update.status === Types.UpdateStatus.Complete) {
    invalidate(["ListAlerts"]);

    // The monitor's own Updates, by what they change.
    switch (update.operation) {
      // The scans of a deleted server no longer count.
      case Types.Operation.DeleteServer:
      case Types.Operation.ScanDisk:
      case Types.Operation.CleanDisk:
        invalidate(
          ["ListLatestDiskScans"],
          ["ListDiskScanSummaries"],
          ["ListDiskScanHistory"],
        );
        break;
      case Types.Operation.UpdateMonitorSettings:
        invalidate(["GetMonitorSettings"], ["ListJobs"]);
        break;
      case Types.Operation.RotateAllServerKeys:
        invalidate(["ListJobs"], ["ListServers"], ["GetServer"]);
        break;
      case Types.Operation.BackupCoreDatabase:
        invalidate(["ListJobs"]);
        break;
      case Types.Operation.RotateCoreKeys:
        invalidate(["GetCoreInfo"]);
        break;
    }

    if (update.target.type === "Server") {
      invalidate(
        ["ListContainers"],
        ["ListAllContainers"],
        ["InspectContainer"],
        ["ListNetworks"],
        ["InspectNetwork"],
        ["ListImages"],
        ["ListAllImages"],
        ["InspectImage"],
        ["ListVolumes"],
        ["ListAllVolumes"],
        ["InspectVolume"],
        ["ListServers"],
        ["GetServer"],
        ["GetHistoricalServerStats"],
      );
    }

    if (update.target.type === "Alerter") {
      invalidate(["ListAlerters"], ["ListFullAlerters"]);
    }
  }
}
