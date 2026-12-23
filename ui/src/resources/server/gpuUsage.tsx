import { Group, Stack, Text } from "@mantine/core";
import { DeviceStats } from "@/lib/stat-charts";

/**
 * Each GPU of the Server with its name, usage and memory, for the
 * hover card of the table cell, which only has room for their numbers.
 */
export default function ServerGpuList({
  stats,
}: {
  stats: DeviceStats | undefined;
}) {
  const gpus = stats?.gpus ?? [];
  return (
    <Stack gap="0.2rem">
      {gpus.map((gpu) => (
        <Group key={gpu.index} gap="md" justify="space-between" wrap="nowrap">
          <Text size="sm" style={{ textWrap: "nowrap" }}>
            <Text span c="dimmed">
              {gpu.index}
            </Text>{" "}
            {gpu.name}
          </Text>
          <Text size="sm" style={{ textWrap: "nowrap" }}>
            <b>{gpu.usage_perc.toFixed(0)}%</b>
            <Text span c="dimmed">
              {" "}
              · {gpu.mem_used_gb.toFixed(1)} of {gpu.mem_total_gb.toFixed(1)} GB
            </Text>
          </Text>
        </Group>
      ))}
    </Stack>
  );
}
