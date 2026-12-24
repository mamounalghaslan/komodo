import {
  AppShell,
  Box,
  Burger,
  Button,
  Center,
  Flex,
  Group,
  Text,
} from "@mantine/core";
import { ThemeToggle } from "mogh_ui";
import { Link } from "react-router-dom";
import UserDropdown from "@/app/topbar/user-dropdown";
import TopbarUpdates from "@/app/topbar/updates";
import OmniSearch, {
  OmniSearchButton,
  OmniSearchIcon,
} from "@/app/topbar/omni-search";
import WebsocketStatus from "@/app/topbar/websocket-status";
import { useRead } from "@/lib/hooks";
import TopbarAlerts from "./alerts";
import KeyboardShortcuts from "./keyboard-shortcuts";

const Topbar = ({
  opened,
  toggle,
}: {
  opened: boolean;
  toggle: () => void;
}) => {
  const version = useRead("GetVersion", {}, { refetchInterval: 30_000 }).data
    ?.version;
  return (
    <AppShell.Header
      // With the search in the middle (lg), the two sides share the
      // room next to it equally, which centers it. A right side which
      // needs more than its share (a long username) takes it from the
      // left, and the search moves over instead of being covered.
      // Without it, the left side has all the room the right side
      // leaves.
      renderRoot={(props) => <Flex align="center" gap="md" {...props} />}
      style={(theme) => ({
        borderColor: theme.colors["accent-border"][1],
      })}
      bg="accent.1"
      // The logo beside all the buttons fits a phone.
      pl={{ base: "xs", sm: "1.3rem" }}
      pr={{ base: 0, sm: "2rem" }}
      py="0rem"
    >
      {/** LEFT AREA */}
      <Group gap="xs" wrap="nowrap" miw={0} flex="1 1 0">
        <Burger
          opened={opened}
          onClick={toggle}
          hiddenFrom="sm"
          size="sm"
          aria-label={opened ? "Close the menu" : "Open the menu"}
        />

        {/* Home. The logo alone on small screens. */}
        <Button
          component={Link}
          to="/"
          variant="subtle"
          c="inherit"
          size="lg"
          px={{ base: 0, sm: "xs" }}
          aria-label="Home"
          leftSection={<img src="/mogh-512x512.png" width={32} alt="" />}
          styles={{ section: { marginRight: 0 } }}
        >
          <Text fw={700} fz="lg" lts="0.1em" ml="sm" visibleFrom="md">
            KOMODO
          </Text>
        </Button>
      </Group>

      {/** OMNI SEARCH */}
      <Center visibleFrom="lg">
        <OmniSearchButton />
      </Center>
      {/* The search modal, opened by either button. */}
      <OmniSearch />

      {/** RIGHT AREA */}
      <Group
        gap="0"
        wrap="nowrap"
        justify="flex-end"
        miw="max-content"
        flex={{ base: "0 0 auto", lg: "1 1 0" }}
      >
        <Box hiddenFrom="lg">
          <OmniSearchIcon />
        </Box>
        {version && (
          <Text c="dimmed" size="sm" mr="sm" visibleFrom="md">
            v{version}
          </Text>
        )}
        <KeyboardShortcuts />
        <WebsocketStatus />
        <TopbarAlerts />
        <TopbarUpdates />
        <ThemeToggle />
        <UserDropdown />
      </Group>
    </AppShell.Header>
  );
};

export default Topbar;
