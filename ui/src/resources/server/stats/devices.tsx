// A stat combined over a Server's disks / GPUs has a button which opens
// a popup with each of them. This is the button and the current usage;
// the history is in device-charts.tsx (apart: it loads recharts).

import { DeviceStats, DeviceStatType, statDevices } from "@/lib/stat-charts";
import { ICONS } from "@/lib/icons";
import { ActionIcon, Modal, SimpleGrid, Stack, Text } from "@mantine/core";
import { useDisclosure } from "@mantine/hooks";
import { Maximize2 } from "lucide-react";
import { StatBar } from "mogh_ui";
import { ReactNode } from "react";

const TITLES: Record<DeviceStatType, string> = {
  Disk: "Usage of each disk",
  Gpu: "Usage of each GPU",
  "Gpu Memory": "Memory of each GPU",
};

/** Opens a popup with `children`, only rendered while it is open. */
export function ExpandDevices({
  type,
  children,
}: {
  type: DeviceStatType;
  children: ReactNode;
}) {
  const [opened, { open, close }] = useDisclosure();
  return (
    <>
      <ActionIcon
        variant="subtle"
        color="gray"
        aria-label={TITLES[type]}
        title={TITLES[type]}
        onClick={open}
      >
        <Maximize2 size="1rem" />
      </ActionIcon>
      <Modal
        opened={opened}
        onClose={close}
        title={<Text size="xl">{TITLES[type]}</Text>}
        size="100rem"
        centered
      >
        {opened && children}
      </Modal>
    </>
  );
}

/** The devices of a Server. */
export type DeviceGroup = {
  id: string;
  /** Shown above its devices, when there are several Servers. */
  name?: string;
  stats: DeviceStats | undefined;
  /** For the disks. No thresholds on a GPU: a busy one is in use. */
  diskWarning?: number;
  diskCritical?: number;
};

/**
 * The icon of a combined stat, with the button to show each device
 * when it combines several.
 */
export function DeviceStatIcon({
  type,
  groups,
}: {
  type: DeviceStatType;
  groups: DeviceGroup[];
}) {
  const Icon = type === "Disk" ? ICONS.Disk : ICONS.Gpu;
  const count = groups.reduce(
    (acc, { stats }) => acc + statDevices(stats, type).length,
    0,
  );
  return (
    <>
      <Icon size="1.3rem" />
      {count > 1 && (
        <ExpandDevices type={type}>
          <DeviceBars type={type} groups={groups} />
        </ExpandDevices>
      )}
    </>
  );
}

function DeviceBars({
  type,
  groups,
}: {
  type: DeviceStatType;
  groups: DeviceGroup[];
}) {
  return (
    <DeviceGroups
      groups={groups.map(({ id, name, stats, diskWarning, diskCritical }) => ({
        id,
        name,
        items: statDevices(stats, type).map((device) => (
          <StatBar
            key={device.key}
            title={device.label}
            icon={undefined}
            description={
              type === "Gpu" ? (
                device.name
              ) : (
                <>
                  <b>{device.usedGb.toFixed(1)} GB</b> of{" "}
                  <b>{device.totalGb.toFixed(1)} GB</b> in use
                </>
              )
            }
            percentage={device.percent}
            warning={type === "Disk" ? diskWarning : undefined}
            critical={type === "Disk" ? diskCritical : undefined}
            w="100%"
          />
        )),
      }))}
    />
  );
}

/** The devices in a grid, under the name of their Server if there are several. */
export function DeviceGroups({
  groups,
}: {
  groups: { id: string; name?: string; items: ReactNode[] }[];
}) {
  return (
    <Stack gap="xl">
      {groups
        .filter(({ items }) => items.length > 0)
        .map(({ id, name, items }) => (
          <Stack key={id} gap="sm">
            {name && (
              <Text fz="lg" fw={500}>
                {name}
              </Text>
            )}
            <SimpleGrid cols={{ base: 1, sm: 2, lg: 4 }}>{items}</SimpleGrid>
          </Stack>
        ))}
    </Stack>
  );
}
