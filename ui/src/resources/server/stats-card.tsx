import { useDashboardPreferences, useRead } from "@/lib/hooks";
import { useServer } from ".";
import { Types } from "komodo_client";
import { useMemo } from "react";
import { ICONS } from "@/lib/icons";
import {
  Center,
  Group,
  Overlay,
  Progress,
  Stack,
  Text,
  useComputedColorScheme,
} from "@mantine/core";
import { ColorIntention, hexColorByIntention } from "mogh_ui";
import { LucideIcon } from "lucide-react";
import { useServerThresholds } from "./hooks";

export interface ServerStatsCardProps {
  id: string;
}

export default function ServerStatsCard({ id }: ServerStatsCardProps) {
  const { preferences } = useDashboardPreferences();
  const server = useServer(id);
  const isServerAvailable = server?.info.state === Types.ServerState.Ok;
  const enabled = preferences.showServerStats && isServerAvailable;

  const {
    cpuWarning,
    cpuCritical,
    memWarning,
    memCritical,
    diskWarning,
    diskCritical,
  } = useServerThresholds(id);

  const intention = (percentage: number, type: StatItemType) => {
    // No thresholds: a busy GPU is a GPU in use.
    if (type === "gpu") return "Good";
    const warning =
      type === "cpu"
        ? cpuWarning
        : type === "memory"
          ? memWarning
          : diskWarning;
    const critical =
      type === "cpu"
        ? cpuCritical
        : type === "memory"
          ? memCritical
          : diskCritical;

    if (percentage >= critical) return "Critical";
    if (percentage >= warning) return "Warning";
    return "Good";
  };

  const stats = useRead(
    "GetSystemStats",
    { server: id },
    {
      enabled,
      refetchInterval: 15_000,
      staleTime: 5_000,
    },
  ).data;

  const serverState = server?.info.state;

  const calculations = useMemo(() => {
    const diskUsed = stats
      ? stats.disks.reduce((acc, disk) => acc + disk.used_gb, 0)
      : 0;
    const diskTotal = stats
      ? stats.disks.reduce((acc, disk) => acc + disk.total_gb, 0)
      : 0;
    const gpus = stats?.gpus ?? [];

    return {
      cpuPercentage: stats?.cpu_perc ?? 0,
      memoryPercentage:
        stats && stats.mem_total_gb > 0
          ? (stats.mem_used_gb / stats.mem_total_gb) * 100
          : 0,
      diskPercentage: diskTotal > 0 ? (diskUsed / diskTotal) * 100 : 0,
      // Averaged over the GPUs, unknown without one.
      gpuPercentage:
        gpus.length > 0
          ? gpus.reduce((acc, gpu) => acc + gpu.usage_perc, 0) / gpus.length
          : undefined,
      isUnreachable: !stats || serverState === Types.ServerState.NotOk,
      isDisabled: serverState === Types.ServerState.Disabled,
    };
  }, [stats, serverState]);

  const {
    cpuPercentage,
    memoryPercentage,
    diskPercentage,
    gpuPercentage,
    isUnreachable,
    isDisabled,
  } = calculations;

  const statItems = useMemo(
    () => [
      {
        label: "CPU",
        icon: ICONS.Cpu,
        percentage: cpuPercentage,
        type: "cpu" as const,
      },
      {
        label: "Memory",
        icon: ICONS.Memory,
        percentage: memoryPercentage,
        type: "memory" as const,
      },
      {
        label: "Disk",
        icon: ICONS.Disk,
        percentage: diskPercentage,
        type: "disk" as const,
      },
      // Only with a GPU.
      ...(gpuPercentage !== undefined
        ? [
            {
              label: "GPU",
              icon: ICONS.Gpu,
              percentage: gpuPercentage,
              type: "gpu" as const,
            },
          ]
        : []),
    ],
    [cpuPercentage, memoryPercentage, diskPercentage, gpuPercentage],
  );
  const theme = useComputedColorScheme();

  if (!server) {
    return null;
  }

  return (
    <Stack
      gap="xs"
      p={isUnreachable || isDisabled ? "xs" : undefined}
      pos="relative"
    >
      {statItems.map((item) => (
        <StatItem
          key={item.label}
          isUnreachable={isUnreachable || isDisabled}
          intention={intention}
          {...item}
        />
      ))}
      {(isUnreachable || isDisabled) && (
        <Center
          renderRoot={(props) => (
            <Overlay
              color="black"
              backgroundOpacity={theme === "dark" ? 0.5 : 0.2}
              zIndex={1 /** to not overlay topbar */}
              {...props}
            />
          )}
        >
          <Text fw="bold" fs="italic" c="dimmed">
            {isDisabled ? "Disabled" : "Unreachable"}
          </Text>
        </Center>
      )}
    </Stack>
  );
}

type StatItemType = "cpu" | "memory" | "disk" | "gpu";

function StatItem({
  icon: Icon,
  label,
  percentage,
  type,
  isUnreachable,
  intention,
}: {
  icon: LucideIcon;
  label: string;
  percentage: number;
  type: StatItemType;
  isUnreachable: boolean;
  intention: (percentage: number, type: StatItemType) => ColorIntention;
}) {
  return (
    <Group gap="xs" wrap="nowrap" c="dimmed">
      <Icon size={13} />
      <Stack gap="0.1rem" w="calc(100% - 20px)">
        <Group justify="space-between">
          <Text size="sm">{label}</Text>
          <Text
            size="sm"
            c={
              isUnreachable
                ? "dimmed"
                : hexColorByIntention(intention(percentage, type))
            }
          >
            {isUnreachable ? "N/A" : `${percentage.toFixed(1)}%`}
          </Text>
        </Group>
        <Progress color="bw" value={percentage} size={4} />
      </Stack>
    </Group>
  );
}
