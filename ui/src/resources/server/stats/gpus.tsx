import { ICONS } from "@/lib/icons";
import { usagePercent } from "@/lib/stats";
import { DataTable, SortableHeader, StatCell } from "mogh_ui";
import { Section } from "mogh_ui";
import { ShowHideButton } from "mogh_ui";
import { Group, Text } from "@mantine/core";
import { useLocalStorage } from "@mantine/hooks";
import { Types } from "komodo_client";

/** The Server's GPUs, each with its current usage. Nothing without a GPU. */
export default function ServerGpus({
  stats,
}: {
  stats: Types.SystemStats | undefined;
}) {
  const [show, setShow] = useLocalStorage({
    key: "server-stats-gpus-show-v1",
    defaultValue: true,
  });
  const gpus = stats?.gpus ?? [];
  if (gpus.length === 0) return null;
  const memUsed = gpus.reduce((acc, gpu) => acc + gpu.mem_used_gb, 0);
  const memTotal = gpus.reduce((acc, gpu) => acc + gpu.mem_total_gb, 0);

  return (
    <Section
      withBorder
      title="GPUs"
      icon={<ICONS.Gpu size="1.3rem" />}
      titleRight={
        <Group ml={{ md: "xl" }} gap="md">
          <Group gap="xs" wrap="nowrap">
            <Text c="dimmed">Memory Used:</Text>
            <Text>{memUsed.toFixed(2)} GB</Text>
          </Group>
          <Group gap="xs" wrap="nowrap">
            <Text c="dimmed">Total:</Text>
            <Text>{memTotal.toFixed(2)} GB</Text>
          </Group>
          <ShowHideButton show={show} setShow={setShow} />
        </Group>
      }
      onHeaderClick={() => setShow((s) => !s)}
    >
      {show && (
        <DataTable
          sortDescFirst
          tableKey="server-gpus"
          data={gpus.map((gpu) => ({
            ...gpu,
            // Unknown (a total of 0) sorts last and shows N/A, not NaN.
            mem_perc: usagePercent(gpu.mem_used_gb, gpu.mem_total_gb) ?? -1,
          }))}
          columns={[
            {
              accessorKey: "index",
              header: ({ column }) => (
                <SortableHeader column={column} title="GPU" />
              ),
              cell: ({ row }) => (
                <div className="overflow-hidden overflow-ellipsis">
                  <Text span c="dimmed">
                    {row.original.index}
                  </Text>{" "}
                  {row.original.name}
                </div>
              ),
            },
            {
              accessorKey: "usage_perc",
              header: ({ column }) => (
                <SortableHeader column={column} title="Usage" sortDescFirst />
              ),
              // No thresholds: a busy GPU is a GPU in use.
              cell: ({ row }) => (
                <StatCell value={row.original.usage_perc} intent="Good" />
              ),
            },
            {
              accessorKey: "mem_perc",
              header: ({ column }) => (
                <SortableHeader column={column} title="Memory" sortDescFirst />
              ),
              cell: ({ row }) => (
                <StatCell
                  value={
                    row.original.mem_perc < 0
                      ? undefined
                      : row.original.mem_perc
                  }
                  intent="Good"
                />
              ),
            },
            {
              accessorKey: "mem_used_gb",
              header: ({ column }) => (
                <SortableHeader
                  column={column}
                  title="Memory Used"
                  sortDescFirst
                />
              ),
              cell: ({ row }) => (
                <>
                  {row.original.mem_used_gb.toFixed(1)} GB of{" "}
                  {row.original.mem_total_gb.toFixed(1)} GB
                </>
              ),
            },
            {
              accessorKey: "temperature_c",
              header: ({ column }) => (
                <SortableHeader
                  column={column}
                  title="Temperature"
                  sortDescFirst
                />
              ),
              // Not every GPU reports its temperature or power draw:
              // `null` from Core then, whatever the generated type says.
              cell: ({ row }) =>
                typeof row.original.temperature_c !== "number" ? (
                  <Text c="dimmed">N/A</Text>
                ) : (
                  <>{row.original.temperature_c.toFixed(0)} °C</>
                ),
            },
            {
              accessorKey: "power_w",
              header: ({ column }) => (
                <SortableHeader column={column} title="Power" sortDescFirst />
              ),
              cell: ({ row }) =>
                typeof row.original.power_w !== "number" ? (
                  <Text c="dimmed">N/A</Text>
                ) : (
                  <>{row.original.power_w.toFixed(0)} W</>
                ),
            },
          ]}
        />
      )}
    </Section>
  );
}
