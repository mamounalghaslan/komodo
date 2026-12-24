import { fmtBytes } from "@/lib/disk";
import { Group, Text } from "@mantine/core";
import { fmtDateWithMinutes } from "mogh_ui";

export default function SizeCell({
  bytes,
  measured_at,
  not_scanned,
}: {
  /** Undefined when it isn't known. */
  bytes?: number;
  /** When the size was measured, if that wasn't now. */
  measured_at?: number;
  /** The size comes from a scan, and the server has none. */
  not_scanned?: boolean;
}) {
  if (bytes === undefined) {
    return <Text c="dimmed">{not_scanned ? "Not scanned" : "Unknown"}</Text>;
  }
  return (
    <Group gap="xs" wrap="nowrap">
      <Text>{fmtBytes(bytes)}</Text>
      {measured_at && (
        <Text c="dimmed" size="sm">
          as of {fmtDateWithMinutes(new Date(measured_at))}
        </Text>
      )}
    </Group>
  );
}
