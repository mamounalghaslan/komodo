import { DeviceStatType, statDevices } from "@/lib/stat-charts";
import { fmtUsedOfTotal } from "@/lib/stats";
import { useServerThresholds } from "@/resources/server/hooks";
import { Group, HoverCard, Progress, Stack, Text } from "@mantine/core";
import { Types } from "komodo_client";
import { ColorIntention, hexColorByIntention } from "mogh_ui";
import { ReactNode } from "react";
import ServerDiskUsage from "../diskUsage";
import ServerGpuList from "../gpuUsage";

/** Each disk of the Server, colored by its own usage. */
export function DiskCell({ server }: { server: Types.ServerListItem }) {
  const { diskWarning: warning, diskCritical: critical } = useServerThresholds(
    server.id,
  );
  return (
    <DeviceCell
      type="Disk"
      stats={server.info.stats}
      labelWidth="7rem"
      intent={(perc) =>
        perc < warning ? "Good" : perc < critical ? "Warning" : "Critical"
      }
      info={<ServerDiskUsage id={server.id} stats={server.info.stats} />}
    />
  );
}

/**
 * Each GPU of the Server: its usage, then its memory. No thresholds: a
 * busy GPU is a GPU in use.
 */
export function GpuCell({ server }: { server: Types.ServerListItem }) {
  return (
    <DeviceCell
      type="Gpu"
      stats={server.info.stats}
      labelWidth="1.25rem"
      intent={() => "Good"}
      info={<ServerGpuList stats={server.info.stats} />}
    />
  );
}

/** A line for each disk / GPU, with their full names on hover. */
function DeviceCell({
  type,
  stats,
  labelWidth,
  intent,
  info,
}: {
  type: DeviceStatType;
  stats: Types.MinimalSystemStats | undefined;
  /** The same on every Server, so the bars line up down the table. */
  labelWidth: string;
  intent: (percent: number) => ColorIntention;
  info: ReactNode;
}) {
  const devices = statDevices(stats, type);
  // No stats (eg. the Server is unreachable), or no such device.
  if (devices.length === 0) return <Text c="dimmed">N/A</Text>;
  return (
    <HoverCard position="left-start">
      <HoverCard.Target>
        {/* Focusable: the card also opens on keyboard focus. */}
        <Stack gap={2} w="fit-content" tabIndex={0}>
          {devices.map(({ key, label, percent, usedGb, totalGb }) => (
            <Group key={key} gap="xs" wrap="nowrap">
              {/* Cut at the start: mount points differ at their end.
                  bdi keeps the leading slash in its place. */}
              <Text size="sm" c="dimmed" truncate="start" w={labelWidth}>
                <bdi>{type === "Disk" ? label : key}</bdi>
              </Text>
              <Progress
                value={percent ?? 0}
                color={hexColorByIntention(intent(percent ?? 0))}
                size="md"
                w={80}
              />
              <Text size="sm" ta="right" w="2.5rem">
                {percent === undefined ? "N/A" : `${percent.toFixed(0)}%`}
              </Text>
              <Text size="xs" c="dimmed" style={{ textWrap: "nowrap" }}>
                {fmtUsedOfTotal(usedGb, totalGb)}
              </Text>
            </Group>
          ))}
        </Stack>
      </HoverCard.Target>
      <HoverCard.Dropdown>{info}</HoverCard.Dropdown>
    </HoverCard>
  );
}
