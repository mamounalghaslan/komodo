import { atomWithStorage, useRead } from "@/lib/hooks";
import { Types } from "komodo_client";
import { useAtom } from "jotai";
import { useServer } from ".";

const statsGranularityAtom = atomWithStorage<Types.Timelength>(
  "stats-granularity-v0",
  Types.Timelength.FiveMinutes,
);

export function useStatsGranularity() {
  return useAtom<Types.Timelength>(statsGranularityAtom);
}

export type ServerAddress = {
  raw: string;
  protocol: "http:" | "https:";
  hostname: string;
};

export function useServerAddress(id: string | undefined): ServerAddress | null {
  const server = useServer(id);

  if (!server) return null;

  const base = server.info.external_address || server.info.address;

  if (!base) return null;

  const parsed = (() => {
    try {
      return new URL(base);
    } catch {
      return new URL("http://" + base);
    }
  })();

  return {
    raw: base,
    protocol: parsed.protocol === "https:" ? "https:" : "http:",
    hostname: parsed.hostname,
  };
}

export function useIsServerAvailable(id: string) {
  return useServer(id)?.info.state === Types.ServerState.Ok;
}

export function useServerStats(id: string) {
  const isServerAvailable = useIsServerAvailable(id);
  return useRead(
    "GetSystemStats",
    { server: id },
    {
      enabled: isServerAvailable,
      refetchInterval: 10_000,
    },
  ).data;
}

const DEFAULT_DISK_LIMITS: Types.DiskLimits = { warning: 75, critical: 95 };

/** The disk limits of every server without its own. */
export function useGlobalDiskLimits(): Types.DiskLimits {
  return useRead("GetMonitorSettings", {}).data?.disk ?? DEFAULT_DISK_LIMITS;
}

/**
 * From which usage the bars change color. Only the disk limits can be
 * set. A server without disk alerts still shows how full its disks are.
 */
export function serverThresholds(
  server: Types.ServerListItem | undefined,
  globalDisk: Types.DiskLimits,
) {
  const rule = server?.info.disk_alerts;
  const disk = rule?.type === "Custom" ? rule.params : globalDisk;
  return {
    cpuWarning: 90,
    cpuCritical: 99,
    memWarning: 75,
    memCritical: 95,
    diskWarning: disk.warning,
    diskCritical: disk.critical,
  };
}

export function useServerThresholds(id: string) {
  const server = useServer(id);
  return serverThresholds(server, useGlobalDiskLimits());
}

/**
 * Whether the container terminals of a Server are disabled. Unknown
 * (its list item not loaded) counts as disabled: the container tabs
 * did so and the stack service tabs didn't, so the same container's
 * Terminals tab differed between the two pages.
 */
export function useContainerTerminalsDisabled(serverId: string | undefined) {
  return useServer(serverId)?.info.container_terminals_disabled ?? true;
}
