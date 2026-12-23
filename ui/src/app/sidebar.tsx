import { fmtBytes } from "@/lib/disk";
import { useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Button, Divider, ScrollArea, Stack, Text } from "@mantine/core";
import { ReactNode } from "react";
import { Link, useLocation } from "react-router-dom";

const Sidebar = ({ close }: { close: () => void }) => {
  const location = useLocation().pathname;
  const scans = useRead("ListDiskScanSummaries", {}).data;
  // A string is a divider, with it as the label.
  const links: (
    | string
    | [label: string, icon: ReactNode, to: string, right?: ReactNode]
  )[] = [
    ["Dashboard", <ICONS.Dashboard size="1rem" />, "/"],
    "Docker",
    ["Containers", <ICONS.Container size="1rem" />, "/containers"],
    ["Images", <ICONS.Image size="1rem" />, "/images"],
    ["Volumes", <ICONS.Volume size="1rem" />, "/volumes"],
    [
      "Cleanup",
      <ICONS.Prune size="1rem" />,
      "/cleanup",
      // What can be freed on all servers.
      scans?.some(({ bytes }) => typeof bytes === "number") && (
        <Text size="xs" c="dimmed">
          {fmtBytes(scans.reduce((sum, { bytes }) => sum + (bytes ?? 0), 0))}
        </Text>
      ),
    ],
    "Activity",
    ["Alerts", <ICONS.Alert size="1rem" />, "/alerts"],
    ["Updates", <ICONS.Update size="1rem" />, "/updates"],
    "",
    ["Settings", <ICONS.Settings size="1rem" />, "/settings"],
  ];
  return (
    <Stack justify="space-between" gap="md" h="96%" m="xl" mt="24" mr="md">
      <ScrollArea scrollbars="y">
        <Stack gap="0.15rem" mr="md">
          {links.map((link) => {
            if (typeof link === "string") {
              return (
                <Divider
                  key={link}
                  my={link ? "0.1rem" : "xs"}
                  label={
                    link && (
                      <Text opacity={0.7} size="sm">
                        {link}
                      </Text>
                    )
                  }
                />
              );
            }
            const [label, icon, to, right] = link;
            const active =
              to === "/"
                ? location === "/" || location.startsWith("/servers")
                : location.startsWith(to);
            return (
              <Button
                key={to}
                variant={active ? "default" : "subtle"}
                component={Link}
                to={to}
                onClick={close}
                leftSection={icon}
                rightSection={right}
                justify="flex-start"
                styles={{ section: { marginLeft: 0 }, label: { flex: 1 } }}
                fullWidth
              >
                {label}
              </Button>
            );
          })}
        </Stack>
      </ScrollArea>
    </Stack>
  );
};

export default Sidebar;
