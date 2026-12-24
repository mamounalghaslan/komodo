import { InfoCard } from "mogh_ui";
import { Group, Stack, Text } from "@mantine/core";
import { Types } from "komodo_client";
import { fmtRateBytes } from "mogh_ui";

export default function ServerNetworkUsage({
  stats,
}: {
  stats: Types.SystemStats | undefined;
}) {
  // Unknown without stats (eg. the server offline): N/A, not 0.
  const rate = (bytes: number | undefined) =>
    stats ? fmtRateBytes(bytes ?? 0) : "N/A";
  return (
    <InfoCard title="Network Usage" w={{ base: "100%", lg: 300 }} gap="xs">
      <Stack gap="0">
        <Group justify="space-between">
          <Text>Ingress</Text>
          <Text>{rate(stats?.network_ingress_bytes)}</Text>
        </Group>
        <Group justify="space-between">
          <Text>Egress</Text>
          <Text>{rate(stats?.network_egress_bytes)}</Text>
        </Group>
      </Stack>
    </InfoCard>
  );
}
