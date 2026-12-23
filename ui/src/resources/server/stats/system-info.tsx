import { DataTable } from "mogh_ui";
import { Section } from "mogh_ui";
import { Types } from "komodo_client";
import { useRead } from "@/lib/hooks";
import { useIsServerAvailable } from "../hooks";
import { ICONS } from "@/lib/icons";

export default function ServerSystemInfo({
  id,
  stats,
}: {
  id: string;
  stats: Types.SystemStats | undefined;
}) {
  const isServerAvailable = useIsServerAvailable(id);
  const info = useRead(
    "GetSystemInformation",
    { server: id },
    { enabled: isServerAvailable },
  ).data;
  const diskTotal = stats?.disks.reduce((acc, curr) => acc + curr.total_gb, 0);
  // Each distinct model once, eg. "2x NVIDIA RTX A6000".
  const gpuCounts = new Map<string, number>();
  for (const gpu of stats?.gpus ?? []) {
    gpuCounts.set(gpu.name, (gpuCounts.get(gpu.name) ?? 0) + 1);
  }
  const gpus = [...gpuCounts]
    .map(([name, count]) => (count > 1 ? `${count}x ${name}` : name))
    .join(", ");
  return (
    <Section title="System Info" icon={<ICONS.Info size="1.3rem" />}>
      <DataTable
        tableKey="system-info"
        data={
          info
            ? [
                {
                  ...info,
                  memTotal: stats?.mem_total_gb,
                  diskTotal,
                },
              ]
            : []
        }
        columns={[
          {
            header: "Hostname",
            accessorKey: "host_name",
          },
          {
            header: "Os",
            accessorKey: "os",
          },
          {
            header: "Kernel",
            accessorKey: "kernel",
          },
          {
            header: "CPU",
            accessorKey: "cpu_brand",
          },
          {
            header: "Arch",
            accessorKey: "cpu_arch",
          },
          // Only with a GPU.
          ...(gpus ? [{ header: "GPU", accessorFn: () => gpus }] : []),
          {
            header: "Core Count",
            accessorFn: ({ core_count, logical_core_count }) =>
              logical_core_count
                ? `${logical_core_count} Logical / ${core_count} Physical Core${(core_count || 0) > 1 ? "s" : ""}`
                : `${core_count} Physical Core${(core_count || 0) > 1 ? "s" : ""}`,
          },
          {
            header: "Total Memory",
            accessorFn: ({ memTotal }) => `${memTotal?.toFixed(2)} GB`,
          },
          {
            header: "Total Disk Size",
            accessorFn: ({ diskTotal }) => `${diskTotal?.toFixed(2)} GB`,
          },
        ]}
      />
    </Section>
  );
}
