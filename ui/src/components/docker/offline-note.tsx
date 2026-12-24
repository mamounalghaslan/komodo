import { Text } from "@mantine/core";
import { Types } from "komodo_client";

/** Names the offline ones of the `servers`: a list leaves their items out. */
export default function OfflineNote({
  servers,
}: {
  servers: Types.ServerListItem[];
}) {
  const offline = servers.filter(
    ({ info }) => info.state === Types.ServerState.NotOk,
  );
  if (!offline.length) return null;
  return (
    <Text c="dimmed" size="sm">
      Offline, so not listed: {offline.map(({ name }) => name).join(", ")}
    </Text>
  );
}
