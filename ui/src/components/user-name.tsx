import { useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Group, Text, TextProps } from "@mantine/core";

/** Who made a change: the admin, or Komodo itself (eg. `System`). */
export default function UserName({
  userId,
  iconSize = "1rem",
  ...textProps
}: TextProps & {
  userId: string;
  iconSize?: string | number;
}) {
  const user = useRead("GetUsername", { user_id: userId }).data;
  return (
    <Group gap="xs" wrap="nowrap">
      <ICONS.User size={iconSize} />
      <Text fz={{ base: "sm", lg: "md" }} {...textProps}>
        {user?.username ?? "Unknown"}
      </Text>
    </Group>
  );
}
