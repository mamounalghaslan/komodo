import { ICONS } from "@/lib/icons";
import { Section } from "mogh_ui";
import { StatBar } from "mogh_ui";
import { usagePercent } from "@/lib/stats";
import { Group, Stack } from "@mantine/core";
import { Types } from "komodo_client";
import { useServerThresholds } from "@/resources/server/hooks";
import { ServerLoadAverage } from "./load-average";
import ServerNetworkUsage from "./network-usage";
import { Clock } from "lucide-react";
import { ServerRamUsage } from "./ram";
import ServerGpuUsage from "./gpu";
import { DeviceStatIcon } from "../devices";

export default function ServerCurrentStats({
  id,
  stats,
}: {
  id: string;
  stats: Types.SystemStats | undefined;
}) {
  const { cpuWarning, cpuCritical, diskWarning, diskCritical } =
    useServerThresholds(id);
  const usedDisk = stats?.disks.reduce((acc, curr) => acc + curr.used_gb, 0);
  const totalDisk = stats?.disks.reduce((acc, curr) => acc + curr.total_gb, 0);
  return (
    <Section title="Current" icon={<Clock size="1.3rem" />}>
      <Group align="stretch">
        <ServerLoadAverage id={id} stats={stats} />
        <Stack w={{ base: "100%", lg: "auto" }}>
          <StatBar
            title="CPU Usage"
            icon={<ICONS.Cpu size="1.3rem" />}
            percentage={stats?.cpu_perc}
            warning={cpuWarning}
            critical={cpuCritical}
            flex="1"
          />
          <ServerRamUsage id={id} stats={stats} />
        </Stack>
        <Stack w={{ base: "100%", lg: "auto" }}>
          <StatBar
            title="Disk Usage"
            icon={
              <DeviceStatIcon
                type="Disk"
                groups={[
                  {
                    id,
                    stats,
                    diskWarning,
                    diskCritical,
                  },
                ]}
              />
            }
            description={
              !!totalDisk && (
                <>
                  <b>{(usedDisk ?? 0).toFixed(1)} GB</b> of{" "}
                  <b>{totalDisk.toFixed(1)} GB</b> in use
                </>
              )
            }
            percentage={usagePercent(usedDisk, totalDisk)}
            warning={diskWarning}
            critical={diskCritical}
          />
          <ServerNetworkUsage stats={stats} />
        </Stack>
        <ServerGpuUsage id={id} stats={stats} />
      </Group>
    </Section>
  );
}
