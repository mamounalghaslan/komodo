import { ICONS } from "@/lib/icons";
import { Button, Divider, ScrollArea, Stack, Text } from "@mantine/core";
import { ReactNode } from "react";
import { Link, useLocation } from "react-router-dom";

const Sidebar = ({ close }: { close: () => void }) => {
  const location = useLocation().pathname;
  // A string is a divider, with it as the label.
  const links: (string | [label: string, icon: ReactNode, to: string])[] = [
    ["Dashboard", <ICONS.Dashboard size="1rem" />, "/"],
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
            const [label, icon, to] = link;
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
                justify="flex-start"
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
