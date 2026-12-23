import { clearLocalDrafts } from "@/lib/utils";
import { useUser } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Button, Menu, Text } from "@mantine/core";
import { MoghAuth } from "komodo_client";
import { LogOut } from "lucide-react";
import { Link } from "react-router-dom";

/** The account's page, and logging out. */
export default function UserDropdown() {
  const user = useUser().data;
  const logOut = () => {
    MoghAuth.LOGIN_TOKENS.remove_all();
    clearLocalDrafts();
    location.reload();
  };
  return (
    <Menu offset={13} position="bottom-end">
      <Menu.Target>
        <Button
          variant="subtle"
          size="lg"
          leftSection={<ICONS.User size="1.3rem" />}
          pl="0.7rem"
          pr={{ base: "-20", lg: "0.7rem" }}
          aria-label={user ? `Account: ${user.username}` : "Account"}
        >
          <Text maw={140} truncate visibleFrom="lg">
            {user?.username}
          </Text>
        </Button>
      </Menu.Target>
      <Menu.Dropdown miw={180}>
        <Menu.Item
          component={Link}
          to="/settings?tab=Account"
          leftSection={<ICONS.Settings size="1rem" />}
        >
          Account
        </Menu.Item>
        <Menu.Item leftSection={<LogOut size="1rem" />} onClick={logOut}>
          Log Out
        </Menu.Item>
      </Menu.Dropdown>
    </Menu>
  );
}
