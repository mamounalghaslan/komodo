import { useServerStats, useServerThresholds } from "@/resources/server/hooks";
import { ICONS } from "@/lib/icons";
import { StatBar } from "mogh_ui";

export default function ServerCpuUsage({ id }: { id: string }) {
  const { cpuWarning, cpuCritical } = useServerThresholds(id);
  const stats = useServerStats(id);
  return (
    <StatBar
      title="CPU Usage"
      icon={<ICONS.Cpu size="1.3rem" />}
      percentage={stats?.cpu_perc}
      warning={cpuWarning}
      critical={cpuCritical}
      flex="1"
    />
  );
}
