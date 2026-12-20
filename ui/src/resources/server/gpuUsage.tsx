import { Group, Stack, Text } from "@mantine/core";
import { Types } from "komodo_client";

/**
 * Each GPU of the Server with its usage and memory, for the hover card
 * of a GPU usage averaged over them: which one is busy, which is full.
 */
export default function ServerGpuList({
  stats,
}: {
  stats: Types.SystemStats | undefined;
}) {
  const gpus = stats?.gpus ?? [];
  if (gpus.length === 0) {
    return (
      <Text size="sm" c="dimmed">
        {stats ? "No GPUs" : "Loading..."}
      </Text>
    );
  }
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
