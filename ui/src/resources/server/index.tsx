import { serverVersionMismatch } from "@/lib/server-version";
import { serverStateIntention } from "@/lib/color";
import { useListItem, useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Wrench } from "lucide-react";
import { RequiredResourceComponents } from "..";
import { Types } from "komodo_client";
import { CopyButton, hexColorByIntention } from "mogh_ui";
import ServerVersion from "./version";
import { Box, Group, HoverCard, Text } from "@mantine/core";
import ConfirmServerPubkey from "./confirm-pubkey";
import ResourceHeader from "../header";
import { useIsServerAvailable } from "./hooks";
import { ServerLoadAverage } from "./stats/current/load-average";
import { ServerRamUsage } from "./stats/current/ram";
import ServerDiskUsage from "./diskUsage";
import ServerCpuUsage from "./stats/current/cpu";
import { HoverError } from "mogh_ui";

export function useServer(
  id: string | undefined,
  useName?: boolean,
  refetchInterval?: number | false,
) {
  return useListItem("Server", id, useName, refetchInterval);
}

export function useFullServer(id: string | undefined) {
  return useRead(
    "GetServer",
    { server: id! },
    { refetchInterval: 30_000, enabled: !!id },
  ).data;
}

export const ServerComponents: RequiredResourceComponents<Types.ServerListItemInfo> =
  {
    useListItem: useServer,

    Icon: ({ id, size = "1rem", noColor }) => {
      const coreVersion = useRead("GetVersion", {}).data?.version;
      const info = useServer(id)?.info;
      const state = info?.state;
      const color = noColor
        ? undefined
        : state &&
          hexColorByIntention(
            serverStateIntention(
              state,
              serverVersionMismatch(coreVersion, info.version),
            ),
          );
      return <ICONS.Server size={size} color={color} />;
    },
  };

export function ServerPageHeader({ id }: { id: string }) {
  const coreVersion = useRead("GetVersion", {}).data?.version;
  const server = useServer(id);
  const versionMismatch = serverVersionMismatch(
    coreVersion,
    server?.info.version,
  );
  return (
    <ResourceHeader
      id={id}
      intent={serverStateIntention(server?.info.state, versionMismatch)}
      icon={ICONS.Server}
      name={server?.name}
      state={
        server?.info.state === Types.ServerState.Ok && versionMismatch
          ? "Version Mismatch"
          : server?.info.state === Types.ServerState.NotOk
            ? "Offline"
            : server?.info.state
      }
      status={server?.info.region}
    />
  );
}

/** The facts under the server page's header. */
export const SERVER_INFO: { [info: string]: React.FC<{ id: string }> } = {
  ServerVersion,
  PublicIp: ({ id }) => {
    const publicIp = useServer(id)?.info.public_ip;
    // A copy button (a keyboard target, and mogh_ui's clipboard
    // fallback), the IP was a clickable group only a mouse reached.
    return (
      <Group gap="xs" wrap="nowrap">
        <ICONS.IP size="1rem" />
        {publicIp ?? "Unknown IP"}
        {publicIp && (
          <CopyButton
            content={publicIp}
            label="public IP"
            size="0.9rem"
            buttonSize="sm"
          />
        )}
      </Group>
    );
  },
  Cpu: ({ id }) => {
    const isServerAvailable = useIsServerAvailable(id);
    const coreCount =
      useRead(
        "GetSystemInformation",
        { server: id },
        {
          enabled: isServerAvailable,
        },
      ).data?.core_count ?? 0;
    return (
      <HoverCard position="bottom-start">
        <HoverCard.Target>
          {/* Focusable: the card also opens on keyboard focus. */}
          <Group gap="xs" tabIndex={0}>
            <ICONS.Cpu size="1rem" />
            {coreCount
              ? `${coreCount} Core${coreCount === 1 ? "" : "s"}`
              : "N/A"}
          </Group>
        </HoverCard.Target>
        <HoverCard.Dropdown>
          <ServerCpuUsage id={id} />
        </HoverCard.Dropdown>
      </HoverCard>
    );
  },
  LoadAvg: ({ id }) => {
    const isServerAvailable = useIsServerAvailable(id);
    const stats = useRead(
      "GetSystemStats",
      { server: id },
      {
        enabled: isServerAvailable,
        refetchInterval: 5_000,
      },
    ).data;

    const one = stats?.load_average?.one;

    return (
      <HoverCard position="bottom-start">
        <HoverCard.Target>
          {/* Focusable: the card also opens on keyboard focus. */}
          <Group gap="xs" tabIndex={0}>
            <ICONS.LoadAvg size="1rem" />
            {one?.toFixed(2) ?? "N/A"}
          </Group>
        </HoverCard.Target>
        <HoverCard.Dropdown>
          <ServerLoadAverage id={id} stats={stats} />
        </HoverCard.Dropdown>
      </HoverCard>
    );
  },
  Memory: ({ id }) => {
    const isServerAvailable = useIsServerAvailable(id);
    const stats = useRead(
      "GetSystemStats",
      { server: id },
      {
        enabled: isServerAvailable,
        refetchInterval: 5_000,
      },
    ).data;
    return (
      <HoverCard position="bottom-start">
        <HoverCard.Target>
          {/* Focusable: the card also opens on keyboard focus. */}
          <Group gap="xs" tabIndex={0}>
            <ICONS.Memory size="1rem" />
            {stats?.mem_total_gb.toFixed(2).concat(" GB") ?? "N/A"}
          </Group>
        </HoverCard.Target>
        <HoverCard.Dropdown>
          <ServerRamUsage id={id} stats={stats} />
        </HoverCard.Dropdown>
      </HoverCard>
    );
  },
  Disk: ({ id }) => {
    const isServerAvailable = useIsServerAvailable(id);
    const stats = useRead(
      "GetSystemStats",
      { server: id },
      {
        enabled: isServerAvailable,
        refetchInterval: 5_000,
      },
    ).data;
    const diskTotalGb = stats?.disks.reduce(
      (acc, curr) => acc + curr.total_gb,
      0,
    );
    return (
      <HoverCard position="bottom-start">
        <HoverCard.Target>
          {/* Focusable: the card also opens on keyboard focus. */}
          <Group gap="xs" tabIndex={0}>
            <ICONS.Disk size="1rem" />
            {diskTotalGb?.toFixed(2).concat(" GB") ?? "N/A"}
          </Group>
        </HoverCard.Target>
        <HoverCard.Dropdown>
          <ServerDiskUsage id={id} stats={stats} withHeader />
        </HoverCard.Dropdown>
      </HoverCard>
    );
  },
  Err: ({ id }) => {
    const err = useServer(id)?.info.err;
    if (!err) return null;
    return (
      <Box>
        <HoverError {...err} />
      </Box>
    );
  },
  Maintenance: ({ id }) => {
    if (!useServer(id)?.info.in_maintenance) return null;
    return (
      <Group gap="xs" wrap="nowrap">
        <Wrench size="1rem" />
        <Text c="yellow">Maintenance window: its alerts are held back</Text>
      </Group>
    );
  },
  ConfirmServerPubkey,
};
